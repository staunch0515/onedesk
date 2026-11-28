# 阶段 2：身份三层（详细设计）

> **状态：用户 2026-11-28 确认，§0 的九件都按推荐。** 2-开发按原-30 等阶段 1“用过”之后开工。
> 依据：[第六章](../06-identity.md)全章（身-1 到身-28）；核-12（[第三章](../03-kernel.md)）；插-16、插-19（[第五章](../05-plugins.md)）；[第十二章](../12-roadmap.md)阶段 2；[阶段 1 设计](1-security-base.md)（尤其 §3.1 的 R1–R8、§4.4、§4.5、§4.9、§13）；决定 D503–D509。`docs/handoff/todo.md` 里没有挂在阶段 2 的条目。
> 现状一律对着代码核实过（2026-11-28 的 `main`，提交 `fcb8b1c`），文中写了代码位置。

---

## 0. 要你定的事

一共九件。前三件最要紧；第 9 件是顺带发现的小事。每件都写了推荐；你说“都按推荐”也行。

**用户 2026-11-28 的答复：都按推荐。** 即：0.1 选甲（13 组恢复码，抄在纸上，不做二维码）；0.2 选甲（一个 macOS 用户账户一个人）；0.3 选甲（第一次启动提示升级，可推迟，升级前不能新签名）；0.4 选甲（配对走文件）；0.5 选甲（作废后才收到的东西标明、插件不自动切换）；0.6 选甲（单位的格式和验法全做，界面只做三件）；0.7 按推荐（单位名“OneDesk”，你常用的 Mac 掌印，恢复卡手抄两份分开放）；0.8 用 `hpke`；0.9 把设置菜单里的页列为原-13 的例外。下文凡写“按 §0.x”的地方，都按这里的结论做。

### 0.1 恢复卡长什么样、怎么保存

**是什么。** 恢复卡就是“身份证的复印件锁在保险柜里”（身-3）。凭它能在任何一台电脑上把你的身份找回来。它丢了、又没有别的保管设备，这个身份就找不回来了。

**为什么要定。** 总设计写的是“一串词（或一个二维码），可以打印或抄下来”。实际做时有三个问题：
1. “一串词”通常用英文单词表。中文用户抄英文单词容易错，而且那张词表的来历不好说清。
2. OneDesk 现在**还不能打印**（打印是阶段 6 的事，书-19）。
3. 二维码要另加一个画二维码的库；电脑上也没法“扫”，要到手机（阶段 9）才用得上。

**选项：**
- **甲（推荐）：** 一串**恢复码**：13 组，每组 5 个字符（数字和大写字母，去掉了容易看混的 I、L、O、U），每组最后一个字符是校验字，**抄错了能指出是第几组**。屏幕上显示，你**抄在纸上**；抄完要你把其中随机两组再输一遍，证明抄对了。另有一个按钮“存成文本文件”，提醒你存到 U 盘、打印后删掉。不做二维码（到阶段 9 手机时再加）。
- 乙：同甲，再加二维码（多一个依赖，暂时没地方用）。
- 丙：先做打印再做身份（打印要提前到这一阶段，范围变大）。

### 0.2 一台电脑只放一个人的身份

**是什么。** 身份不属于工作区了（身-28），它放在 OneDesk 的数据目录里。那么同一台电脑上能不能有两个人的身份？

**为什么要定。** 总设计没写。它决定“我的身份”页是一个人还是一个列表。

**选项：**
- **甲（推荐）：** **一个 macOS 用户账户 = 一个人。** 家里两个人共用一台电脑，就像现在这样各用各的 macOS 账户（数据目录和钥匙串本来就是分开的）。除了自己，你还可以掌管几个**单位**的公章（§11），那是另一回事。
- 乙：一台电脑可以放几个人的身份，签名时选用哪一个。界面和规则都复杂得多。

### 0.3 现有身份什么时候升级

**是什么。** 你现在的工作区里已经有身份（一把钥匙）。这一阶段要把它**直接升为你的根钥匙**（身-10），同时给你做恢复卡、生成这台电脑的设备钥匙。恢复卡必须你本人看着抄，所以升级不能悄悄在后台做完。

**选项：**
- **甲（推荐）：** 更新后第一次打开，弹一次提示“你的身份要升级一下（两分钟）”，可以“以后再说”。没升级之前，**已经签的东西照样能验**，但新的签名（签章、发布、寄出、构建插件）会说“先在‘我的身份’里完成升级”，并带一个按钮直接过去。
- 乙：不升级也能照旧用老钥匙签。这要在新版本里继续写老格式的签名，违反阶段 1 定的“旧格式只读不写”（R7）。不推荐。

### 0.4 配对新电脑，这一阶段走文件

**是什么。** 加一台新电脑（配对，身-6），总设计说“两台设备之间直接传，或者经同步箱、信箱”。同步箱是阶段 5，信箱是阶段 8，这一阶段都还没有。

**选项：**
- **甲（推荐）：** 走文件。新电脑做一个“配对请求”小文件，你用 AirDrop、U 盘或共享文件夹拿到老电脑上打开；老电脑上核对一串短指纹、点“同意”，存出一张新的身份卡；再把这张卡拿回新电脑打开，配对完成。到阶段 5 有了同步箱，同一个流程改成自动送。
- 乙：这一阶段不做配对，只做“用恢复卡加新电脑”。用起来更简单，但你每加一台电脑都要把恢复卡拿出来。

### 0.5 已经作废的设备，以前签的东西

**是什么。** 一台电脑丢了，你作废它（身-12）。总设计说“作废时间之后的签名不认”。但签名上的时间是那台电脑**自己写的**：偷到电脑的人可以把时间往前写，假装是作废之前签的。

**选项：**
- **甲（推荐，比总设计严一点）：** 作废之前你**已经收到**的东西照旧有效。作废之后才收到的、自称是作废之前签的东西：显示“签名的那台电脑已经作废，签名时间没法证实”；插件**不自动切换**、要你确认；书照样能导入但带着这句提示。
- 乙：照总设计字面，只看签名上写的时间。

### 0.6 单位这一块做到哪

**是什么。** 单位有自己的“公章”（单位根钥匙），给成员发“成员证”，成员可以以单位名义签名（身-20 到身-23）。第十二章说，“成员以单位名义签名”的完整流程可以拆到阶段 7 之前，但**官方发行身份必须这一阶段就有**（阶段 3 要用它发行）。

**选项：**
- **甲（推荐）：** 这一阶段把单位的**格式和验法全部做完**；界面只做三件：建一个单位、给**你自己**发成员证、以单位名义签插件包。给别人发成员证、作废成员证的界面，拆到阶段 7 之前（格式这时已经定了，到时只是加界面）。
- 乙：这一阶段全做，包括给别人发证、作废的界面。现在没有第二个人可以试。
- 丙：官方身份先当成一个“人”来签，阶段 7 再改成单位。到时官方插件要换一种签法，读者那边要再确认一次。不推荐。

### 0.7 官方发行身份谁保管、恢复卡放哪

**是什么。** OneDesk 官方插件（和以后的应用更新）要用一个**单位身份**签名（身-24、插-16）。这是运营上的事，第十二章把它列给你：“官方发行钥匙由谁保管、恢复卡放在哪”。

**我的推荐：** 单位名字叫“OneDesk”。**你这台常用的 Mac 是掌印的保管设备**；恢复卡**手抄两份**，一份放家里，一份放另一个地方（比如办公室的抽屉），不要拍照、不要存在网盘里。你自己的身份拿一张“发行”的成员证，平时打包官方插件时用你这台电脑的设备钥匙签（§11.4）。官方单位的身份卡（只有公开的部分）放进代码仓库，随 OneDesk 一起发出去，这样每个装了 OneDesk 的人都认得官方。

### 0.8 加密要加的新依赖

**是什么。** “加密给别人”（身-25）要用现成的加密库，不自己写。按硬性规则 9，新依赖要写清用途、替代方案、许可证（§16.3）。

**我的推荐：** 用 `hpke`（MIT / Apache-2.0）这一个库做“X25519 + 带认证的加密”的标准做法（RFC 9180），它会带进来 `x25519-dalek`（BSD-3-Clause）、`chacha20poly1305`、`hkdf`（MIT / Apache-2.0）等几个小库，许可都在允许的范围。这一阶段只做出能力、写好测试，**还没有地方用它**（阶段 5 的书钥、阶段 6 的来件加密才用上，第十二章已经这样排）。

### 0.9 设置里的几页不选环境（顺带发现）

**是什么。** 原-13 说“每个标签页都能选环境”，例外要你同意，现有的例外是欢迎页、插件市场浏览页、已授权文件夹页。核实时发现，“我的身份”、“密钥”、“AI 设置”这几页**现在就不选环境**（代码里写着不用环境，`identity-page.tsx:14`、`secrets-page.tsx:24`、`ai-settings-page.tsx:16`），但不在例外名单里。这不是这一阶段加的，是已有的状况。

**我的推荐：** 把“设置菜单里的页”整体列为原-13 的例外（它们管的是你自己和这台电脑，不是哪一份资源，换环境没有意义）。这一阶段“我的身份”页照旧不选环境。

---

## 1. 这一阶段做什么、不做什么

### 1.1 用大白话说一遍

现在是“一个工作区一把钥匙”。改成照现实里的三样东西：

| 现实 | OneDesk | 放在哪 |
|---|---|---|
| 身份证（一个人一个，轻易不拿出来） | **根钥匙**：它的指纹就是“你是谁” | 保管设备的钥匙串里；另有恢复卡 |
| 每个办公地点一枚私章 | **设备钥匙**：平时一切签名都用它 | 每台电脑自己的钥匙串里，不离开这台电脑 |
| 授权书：“这枚章是我的” | **设备证**：根钥匙签给每台电脑的一张证 | 身份卡里，也跟着每个签名走 |
| 挂失 | **作废单** | 身份卡里 |
| 换证，旧证上注明“换发新证” | **换钥声明** | 身份卡里 |
| 名片 | **身份卡**（第 2 版） | 你发给别人；别人放在通讯录里 |
| 单位公章、工作证 | **单位根钥匙**、**成员证** | 掌印人的保管设备；成员手里 |

别人只要认识你的**根指纹**（就是你现在身份的那个指纹，升级之后不变），就能验你任何一台电脑签的东西。

### 1.2 做的

| # | 事 | 条文 | 本文 |
|---|---|---|---|
| 1 | 签过的单据的统一写法：设备证、作废单、换钥声明、成员证、身份卡第 2 版、配对请求 | 身-5、身-12、身-13、身-16、身-17、身-21 | §4 |
| 2 | 人的身份存在数据目录的“身份”文件夹；钥匙串里的账户；工作区只记主人 | 身-8、身-28 | §5 |
| 3 | 建立身份、恢复卡、保管设备 | 身-1 到身-3、身-11 | §6.1–§6.3 |
| 4 | 现有身份升为根钥匙 | 身-10 | §6.4 |
| 5 | 配对；用恢复卡加入 | 身-4 到身-6 | §6.5、§6.6 |
| 6 | 作废、换钥、改名字、删除 | 身-12 到身-15 | §6.7–§6.10 |
| 7 | 签名的统一写法（`signature.json` 第 2 版）和验法；别人怎么看待钥匙变了；通讯录 | 身-7、身-14、身-16 到身-19、身-27 | §7 |
| 8 | 签章、资源包、来件、插件包跟着改；`.publishers.json` 升成根指纹；编号前缀归出版者 | 第六章 §8；插-16、插-19 | §8 |
| 9 | 操作者带人和设备 | 身-9、核-12 | §9 |
| 10 | 加密给别人（只做出能力） | 身-25、身-26 | §10 |
| 11 | 单位和成员证；官方发行身份；官方插件签名 | 身-20 到身-24、插-16 | §11 |

### 1.3 不做的

- **把身份经工作区单元带到别的设备**（身-28 后半）：阶段 5（同步）。这一阶段的另一台电脑靠配对文件或恢复卡加入（§0.4）。
- **作废设备后更换书钥**（身-12 第 2 点）：书钥是阶段 5 才有的东西。
- **来件加密**：第十二章把它排在阶段 6（共-7 起）。这一阶段只有加密的能力和测试（§10）。来件照旧不加密。
- **身份登记处**（身-18 的第三种来源、身-15 的担保）：阶段 8。
- **给别人发成员证、作废成员证的界面**：按 §0.6 的推荐拆到阶段 7 之前。
- **操作者“对账”**（核-12 后半）：对账是阶段 5 的事。
- **设备的“曾用号”**（同-12）：流水是阶段 4 的事；设备证里留一个可选的位置（§4.2）。
- 不做手写签名、证书机构的证书、国密、阈值签名（第六章 §9）。
- 不加新的界面功能（原-18）：新出现的只是“我的身份”页里的这些事，和确认框、签名说明里的几句话。

---

## 2. 现状（对着代码核实）

### 2.1 身份

- 一个工作区一把 Ed25519 钥匙。私钥是 32 字节种子，存在钥匙串（服务名正式版 `onedesk`、开发版 `onedesk-dev`，`crates/kernel/src/secrets.rs:125-132`），账户 `<工作区编号>/#identity`（`crates/kernel/src/identity.rs:128-130`）。名字里不会有 `#`，所以插件碰不到。
- 公钥、名字、单位、建立时间在工作区的库里，表 `identity`，只有一行（迁移 `0019_identity.sql`）。读写在 `identity.rs:103-123`。
- 建立：`identity_create`（`identity.rs:229-245`）用 `getrandom` 生成种子，**先写钥匙串再写库**。删除：`identity_delete`（`identity.rs:260-268`）先删库里那一行，再删钥匙串。
- 签名的入口只有两个：`Inner::sign(message)`（`identity.rs:148-151`，签章用）和 `Inner::signer()`（`identity.rs:153-156`，交给格式库，资源包、来件、插件包用）。
- “这把公钥是谁”：`signed_by`（`identity.rs:158-174`）给出 `self`（自己）、`checked`、`unchecked`、`unknown`。插件包的签名状态 `plugin_signing`（`identity.rs:176-198`）。
- 界面：右上角“设置”（齿轮）菜单里的“我的身份”（`src/workbench/parts/top-bar.tsx:123`），页面在 `src/workbench/pages/identity-page.tsx`（286 行）：没有身份时填名字、单位、“建立我的身份”；有了显示名字、单位、指纹、“导出身份卡”、“删除身份”；下面是通讯录。协议方法 `identity.get/create/update/delete/exportCard`、`contact.importCard/setChecked/exportCard`（`crates/protocol/src/lib.rs:2334-2348`），都在工作进程里。

### 2.2 身份卡和通讯录

- 身份卡 `.odid` 第 1 版（`crates/formats/src/card.rs`）：`format, name, org, publicKey, fingerprint, createdAt, signature`；签名盖逐项列出的字段 `onedesk-card/1\n名字\n单位\n公钥\n时间`。阶段 1 已经让它在 `format` 大于 1 时说“版本太新”（`card.rs:47-49`）。第 1 版不许再加键（R3、阶段 1 §3.6）。
- 指纹：公钥 SHA-256 的前 16 字节，8 组 4 位大写十六进制（`crates/formats/src/keys.rs`）。
- 通讯录：内核类型 `core:contact`，每个指纹一个联系人；`body` 里有 `publicKey`、`fingerprint`、`org`、`checked`、`source`（`card` 或 `package`）、`card`（`identity.rs:306-336`）。公钥和指纹建好以后永远不改（`identity.rs:79-101` 的检查）。

### 2.3 签名用在哪

| 东西 | 签的原文 | 存在哪 | 代码 |
|---|---|---|---|
| 签章 | `onedesk-stamp/1\n编号\n内容摘要\n名称\n签名人\n时间` | 库表 `stamps` 的 `signer_key`、`signer_name`、`content_hash`、`signature` 四列 | `crates/kernel/src/stamps.rs:53-55`、`:204`；验：`stamps.rs:84-113` |
| 资源包、来件、回件（第 2 版） | `onedesk-package/2` + 每个条目的 SHA-256 | 包里的 `signature.json`（第 1 版） | 写：`packages.rs:261`、`letters.rs:246`；读：`crates/formats/src/package.rs` |
| 插件包 | `onedesk-plugin/1` + 编号、版本、每个文件的 SHA-256 | 包里的 `signature.json`（第 1 版） | 写：`pluginbuild.rs:135-137`；验：`crates/formats/src/plugin.rs` |
| 身份卡 | 见 §2.2 | 卡里 | `card.rs` |

- `signature.json` 第 1 版（`crates/formats/src/sigfile.rs`）：`format: 1, publisher, publicKey, fingerprint, signature`。**只认 `format: 1`**，更大的报 `tooNew`（`sigfile.rs:83-87`）；不认识的键忽略（阶段 1 特意留给这一阶段加设备证，`sigfile.rs:13`）。
- 资源包里还有一个 `publisher` 字段，存的是**发布它的工作区的编号**（`packages.rs:401` 拿它和 `self.ws.id` 比），不是人。副本表 `copies` 的 `publisher_key` 记出版者的公钥，“同一出版者才能更新”比的是它（`packages.rs:394-407`）。
- 来件表 `letters.peer_key`、回件表 `letter_replies.from_key` 记对方的公钥；来件的收件人 `to` 是一组指纹（`letters.rs:283-290`）。

### 2.4 插件的出版者（阶段 1）

- `<数据目录>/plugins/.publishers.json` 第 1 版：每个插件编号一项，记第一个签了名的版本的**公钥**（`crates/kernel/src/publishers.rs:17-40`）；只有主进程写（`crates/host/src/publishers.rs`），工作进程读。
- 规则表 `publishers::decide`：编号是随应用安装的 → 拒；签名不对 → 拒；有记录、没签名 → 拒；有记录、公钥不同 → 拒（`otherPublisher`）……（阶段 1 §4.5，D507）。
- 索引 `plugins/.index` 第 2 版，每项带签名状态 `StoredSigning`（`publishers.rs:63-80`）。

### 2.5 操作者

- `Actor` 只有 `User`、`Core`、`Plugin{id,version}`、`Ai{client}`，写成文字 `user`、`core`、`plugin:编号@版本`、`ai:客户端`（`crates/kernel/src/pipeline.rs:22-40`）。
- 这串文字存进 `revisions.actor`、`audit.actor`（迁移 `0001_init.sql`）、`stamps.actor`、`stamp_log.actor`。外壳原样显示：信息面板的历史（`src/workbench/parts/info-panel.tsx:108`）、审计页的“操作者”一列和筛选（`src/workbench/pages/audit-page.tsx:55`、`:97`）。

### 2.6 其他

- 主进程按 `<数据目录>/workspaces/*/.workspace.json` 认识每个工作区（`crates/host/src/workspaces.rs:89`），文件里有工作区的 `id` 和 `name`（`crates/kernel/src/workspace.rs:45-55`）。
- 主进程能按前缀列出钥匙串的账户，**只读属性、不读值，所以不弹提示**（`secrets.rs:62-73`）。
- 工作进程启动时拿到工作区和插件文件夹的路径（`crates/worker/src/main.rs:34-58`、`:112`），没有身份文件夹的路径。
- 现有依赖里有 `ed25519-dalek` 2 和它带进来的 `curve25519-dalek`、`zeroize`、`getrandom` 0.3；**没有** X25519、对称加密、HKDF（查 `Cargo.lock`）。
- `pnpm plugin:pack`（`scripts/plugin-tool.mjs:140`）用 Node 自己打 zip，**不签名**。`onedesk-plugin` 命令行（`crates/host/src/bin/onedesk-plugin.rs`）只有 `check`。

---

## 3. 几个词

写给开发会话看的，下文照这些词用。

| 词 | 意思 |
|---|---|
| **根指纹** | 人或单位的根公钥的指纹（8 组 4 位）。“是谁”只看它。 |
| **设备编号** | 设备签名公钥的指纹（身-5），写法同上。 |
| **单据** | 一份签了名的小东西，按 R4 的“单个文件”写法（§4.1）。设备证、作废单、换钥声明、成员证、配对请求都是单据。 |
| **身份卡第 2 版** | 根钥匙签的一张卡，里面装着这个人的全部单据（§4.6）。 |
| **签名块** | `signature.json` 第 2 版的内容：设备的签名 + 设备证 + 可选的成员证 + 签名人的身份卡（§7.1）。签章在库里存的也是它。 |
| **保管设备** | 钥匙串里有根钥匙的设备（身-3）。 |
| **掌印人** | 保管单位根钥匙的人（身-20）。 |

---

## 4. 文件格式

全部放进格式库 `crates/formats`（核-9），是公开规范的参考实现（R8）。新模块：`doc`（单据）、`identity`（设备证、作废单、换钥声明、成员证、配对请求）、`card`（加第 2 版）、`recovery`（恢复码）、`seal`（签名块）、`envelope`（加密信封）。

### 4.1 单据的统一写法（R4 的“单个文件”）

```json
{ "signed": "<一段 JSON 文本>", "signature": "<128 位小写十六进制>" }
```

- 签名盖的是 `<域名字符串>\n<signed 的 UTF-8 字节>`（R6：域名字符串带版本）。`signed` 原样保存，**读的一方不重写它**。
- `signed` 里的 JSON：不认识的键忽略（R3），它们在签名之内。
- 单据可以单独成文件（配对请求），也可以作为对象嵌在别的 JSON 里（身份卡、签名块）。嵌进去时整个对象原样搬，`signed` 那段文字一个字不改。
- 每种单据的域名字符串和签名人：

| 单据 | 域名字符串 | 谁签 |
|---|---|---|
| 设备证 | `onedesk-device/1` | 人的根钥匙 |
| 作废单 | `onedesk-revoke/1` | 人或单位的根钥匙 |
| 换钥声明 | `onedesk-rotate/1` | **旧**根钥匙 |
| 成员证 | `onedesk-member/1` | 单位的根钥匙 |
| 配对请求 | `onedesk-pair/1` | 新设备自己的签名钥匙（证明这把钥匙在它手里） |
| 身份卡 | `onedesk-card/2` | 人或单位的根钥匙 |

格式库接口：

```rust
// crates/formats/src/doc.rs
pub struct Doc { pub signed: String, pub signature: String }
/// Checks `signature` over `<domain>\n<signed>` with `public_key`, then parses `signed`.
pub fn open<T: DeserializeOwned>(doc: &Doc, domain: &str, public_key: &str) -> Result<T, FormatError>;
pub fn make<T: Serialize>(body: &T, domain: &str, signer: &dyn Signer) -> Result<Doc, FormatError>;
```

### 4.2 设备证 `onedesk-device/1`

`signed` 的键：

| 键 | 必须 | 内容 |
|---|---|---|
| `root` | 是 | 人的根指纹 |
| `rootKey` | 是 | 人的根公钥（64 位十六进制）；`fingerprint(rootKey)` 必须等于 `root` |
| `device` | 是 | 设备编号 = `fingerprint(signKey)` |
| `name` | 是 | 设备名，例如“办公室的 MacBook”（最长 100 字） |
| `signKey` | 是 | 设备签名公钥（Ed25519） |
| `boxKey` | 是 | 设备收信公钥（X25519，32 字节，64 位十六进制） |
| `since` | 是 | 从何时起有效（毫秒） |
| `issued` | 是 | 签发时间 |
| `formerIds` | 否 | 这台设备的曾用号（同-12，阶段 4 用） |

### 4.3 作废单 `onedesk-revoke/1`

| 键 | 必须 | 内容 |
|---|---|---|
| `root`、`rootKey` | 是 | 签发者（人或单位）的根 |
| `target` | 是 | `device`（作废一台设备）或 `member`（单位作废一张成员证） |
| `id` | 是 | 设备编号；或成员证的 `id` |
| `at` | 是 | 从何时起作废（可以早于签发时间：“从丢的那天起”） |
| `reason` | 否 | `lost`、`stolen`、`retired`、`left`（离开单位），只供显示 |
| `issued` | 是 | 签发时间 |

作废不能撤销（就像挂失了的证不能“取消挂失”）：找回来的设备，重新配对一次。

### 4.4 换钥声明 `onedesk-rotate/1`

| 键 | 必须 | 内容 |
|---|---|---|
| `old`、`oldKey` | 是 | 旧根 |
| `new`、`newKey` | 是 | 新根 |
| `at` | 是 | 签发时间 |
| `reason` | 是 | `suspected`（怀疑泄露）、`lostCustodian`（保管设备丢了）、`merged`（升级时把另一个工作区的旧身份并进来，§6.4）、`routine` |

### 4.5 成员证 `onedesk-member/1`

| 键 | 必须 | 内容 |
|---|---|---|
| `id` | 是 | 这张证的编号（随机 32 位十六进制） |
| `org`、`orgKey`、`orgName` | 是 | 单位的根 |
| `member`、`memberKey`、`memberName` | 是 | 成员的根 |
| `title` | 否 | 职务，只供显示 |
| `may` | 是 | 能以单位名义做的事，取自 `publish`（发行：资源包、插件包、以后的发行清单）、`stamp`（签章）、`letters`（收发文）；至少一项 |
| `since`、`until` | 是 | 有效期（`until` 可以是 `null`：一直有效，直到作废） |
| `issued` | 是 | 签发时间 |

### 4.6 身份卡第 2 版 `.odid`

照 R4 的单个文件写法：

```json
{ "format": 2, "signed": "<JSON 文本>", "signature": "<根钥匙的签名>" }
```

签名盖 `onedesk-card/2\n<signed>`。`signed` 的键：

| 键 | 必须 | 内容 |
|---|---|---|
| `kind` | 是 | `person` 或 `org` |
| `name` | 是 | 名字（最长 100 字） |
| `org` | 否 | 人的单位（只供显示，和成员证无关） |
| `rootKey`、`fingerprint` | 是 | 根公钥和它的指纹 |
| `serial` | 是 | 序号，只增不减（身-16） |
| `updatedAt` | 是 | 这一版的时间 |
| `devices` | 是 | 设备证单据的列表（单位的卡为空） |
| `revoked` | 是 | 作废单的列表 |
| `previous` | 是 | 换钥声明的列表，可以有几代（升级时并进来的旧身份也在这里） |
| `memberOf` | 否 | 愿意公开的成员证（这一阶段 OneDesk 不往里放，留给阶段 7） |

和总设计第六章 §5 的草图相比：`devices[]` 不再另列 `id, name, signKey…` 一套字段，**直接放设备证本身**（字段都在证里，省得两份对不上）。

**读卡的规矩（格式库 `card::read`）：**
1. `format: 1` → 按第 1 版读（`card.rs` 现有的代码冻结，R7）：那把公钥当根，没有设备表（身-17）。
2. `format: 2` → 验外层签名；逐个验每张单据：设备证、作废单的根必须是这张卡的根；换钥声明的 `new` 必须是这张卡的根，或者是另一张换钥声明的 `old`（连成一条链，最后连到这张卡的根）。**有一张不对，整张卡不收**（`badCard`）。
3. `format` 大于 2 → `tooNew`。
4. 大小上限从 64 KB 提到 256 KB（几十台设备也够）。

**一张卡就是“一袋根钥匙签过的单据”。** 这一点很要紧，它让合并变得简单：同一个人的两张卡（比如两台电脑各自加了一台新设备）合起来，就是把两袋单据倒在一起：设备证、作废单、换钥声明都取并集；名字和单位取序号大的那张；合出来的序号是两者中大的加一。作废单只会增加，所以**旧卡没法让作废了的设备复活**——这就是防回放（身-16）。序号只管名字这类“会改的字段”：拿到序号比见过的小的卡，名字不采用，里面的单据照样并进来。

### 4.7 配对请求 `.odpair`

就是一张单据（§4.1），单独成文件，域名 `onedesk-pair/1`，用新设备自己的签名钥匙签。`signed`：`name`（设备名）、`signKey`、`boxKey`、`at`。

- **核对码**：设备编号的前 4 组（16 位十六进制），新旧两台电脑上都大字显示。伪造一个前 4 组相同的钥匙要算 2⁶⁴ 次，做不到。
- 配对的“回执”不是新格式：就是保管设备存出来的、含有这台新设备的设备证的**身份卡**。

### 4.8 恢复码

- 内容：根钥匙的 32 字节种子。
- 写法：Crockford Base32（`0-9`、`A-Z` 去掉 `I L O U`），256 位写成 52 个字符（末尾补 4 个 0 位），分成 13 组、每组 4 个字符；每组后面加 1 个**校验字**：`SHA-256("onedesk-recovery/1" ‖ 组号 ‖ 这 4 个字符)` 的前 5 位。所以是 **13 组 × 5 个字符**。
- 输入时：大小写不论，空格和横线忽略，`I`、`L` 当 `1`，`O` 当 `0`；某一组校验不对，说“第 N 组好像抄错了”。
- 恢复出来以后，先显示这把根钥匙的**指纹和名字**（名字从这台电脑已有的卡里找；没有就只显示指纹），问“是这个身份吗”，再往下做。
- 不加口令（§0.1 甲；现实里的身份证复印件也没有口令）。
- 格式库：`recovery::encode(seed) -> Vec<String>`（13 组）、`recovery::decode(text) -> Result<[u8; 32], RecoveryError>`（`RecoveryError::Group(n)`、`Length`）。

---

## 5. 存在哪（身-28、身-8）

### 5.1 身份文件夹

`<数据目录>/identity/`（正式版 `~/Library/Application Support/onedesk/identity/`，开发版在 `onedesk-dev` 下面，D264）。**只有主进程写**（写临时文件再改名，一把锁），工作进程只读，同 `.publishers.json` 的做法。

| 文件 | 内容 | 公开吗 |
|---|---|---|
| `me.odid` | 自己的身份卡第 2 版（合并后最新的） | 公开（就是发给别人的那张） |
| `device.json` | 这台电脑：`{ format: 1, device, name, signKey, boxKey, createdAt, root }`（`root`：已经加入的那个人的根指纹；还在等配对时为 `null`） | 本机的，不发出去 |
| `orgs/<根指纹去空格>.odid` | 自己掌印的单位的身份卡 | 公开 |
| `memberships/<成员证 id>.json` | 自己持有的成员证（单据原样） | 自己决定发不发 |
| `upgrade.json` | 升级的记录：哪天、从哪几个工作区的哪几把旧钥匙升上来（§6.4） | 本机的 |

没有私钥。名字以外没有任何可能是秘密的东西。

### 5.2 钥匙串里的账户

服务名不变（`onedesk` / `onedesk-dev`）。新增的账户都**不带工作区编号**，以 `#` 开头，所以插件的密钥名（不能含 `#`）和工作区的账户（以 32 位编号开头）都碰不到它们；删除工作区（按 `<工作区编号>/` 前缀删）也不会删掉它们。

| 账户 | 值 | 在哪些电脑上有 |
|---|---|---|
| `#person/root` | 人的根钥匙种子（64 位十六进制） | 只在保管设备上 |
| `#device/sign` | 这台电脑的签名钥匙种子 | 每台电脑，永远不离开 |
| `#device/box` | 这台电脑的收信钥匙（X25519 私钥） | 每台电脑，永远不离开 |
| `#org/<根指纹去空格>/root` | 单位的根钥匙种子 | 只在掌印人的保管设备上 |

“这台电脑是不是保管设备”**只看钥匙串里有没有 `#person/root`**，不另外记，免得两处对不上。

旧的 `<工作区编号>/#identity`：升级成功以后删掉（§6.4 第 6 步）。

### 5.3 工作区只记主人（身-8）

新迁移 `0022_owner.sql`：

```sql
-- Stage 2 (身-8): a workspace has no key of its own any more; it has an owner (a person's root fingerprint).
CREATE TABLE IF NOT EXISTS owner (id INTEGER PRIMARY KEY CHECK (id = 1), root TEXT NOT NULL, root_key TEXT NOT NULL, since INTEGER NOT NULL);
-- Stage 2 (身-27): a stamp signed by a device carries its signature block; the old columns stay for the old stamps.
ALTER TABLE stamps ADD COLUMN seal TEXT;
```

- `identity` 表**不删、以后不再写**：它是这个工作区升级前的身份，留着为了认出“以前签的章是我签的”（`signed_by` 的 `self`）。
- 工作进程打开工作区时：本机已经有人的身份（`me.odid` + `device.json.root`），而这个工作区还没有主人 → 写主人（经写入管线，`Command::Owner`，审计 `workspace.owner`）。`identity` 表里那把旧钥匙，如果就是根或者在根的换钥声明里，什么都不用问；如果不是（比如从别人那里导入的工作区），“我的身份”页上写一句“这个工作区原来的身份是 某某（指纹…），不是你”，不做别的。
- 升级测试（硬性规则 6）：用 `crates/kernel/tests/common/sample_db.rs` 的 1.1.0 样本库升到 0022，`owner` 表是空的、`stamps` 多一列空的 `seal`，原有数据不变。

### 5.4 工作进程怎么拿到身份

- `onedesk-worker` 多一个参数 `--identity <目录>`（主进程传 `<数据目录>/identity`；测试传临时目录）。
- 工作进程读 `me.odid`、`device.json`（按修改时间缓存，变了就重读）；签名时从钥匙串取 `#device/sign`。
- 内核里**只剩一个签名入口**：`Inner::sealer() -> KResult<Sealer>`，`Sealer` 实现格式库的 `seal::Sealer`（§7.1）。旧的 `sign()`、`signer()` 删掉。没有身份 → `invalid/noPerson`；有旧身份还没升级 → `invalid/notUpgraded`；这台电脑在等配对 → `invalid/notJoined`；这台电脑被作废了 → `invalid/deviceRevoked`。

---

## 6. 流程

每个流程写：在哪点、看到什么、背后做了什么。界面都在“我的身份”页（§13）。

### 6.1 建立身份（这台电脑上还没有任何身份）

1. 填名字、单位（可空），点“建立我的身份”。
2. 主进程生成三把钥匙：根钥匙、本机签名钥匙、本机收信钥匙；**先写钥匙串**（`#person/root`、`#device/sign`、`#device/box`），再写 `device.json` 和 `me.odid`（序号 1，里面一张本机的设备证）。这台电脑是保管设备。
3. 接着显示恢复卡（§6.2）。

### 6.2 恢复卡

1. 显示：名字、根指纹、日期、13 组恢复码。下面三个按钮：“我抄好了”、“存成文本文件…”、“以后再抄”。
2. 点“我抄好了”：随机问两组（“请输入第 4 组和第 11 组”），对了才算抄好。
3. “以后再抄”可以，但“我的身份”页顶上一直挂着一条提示“你还没有抄下恢复卡”，直到抄好为止（记在 `device.json` 的 `recoveryConfirmed`）。
4. 在保管设备上随时可以再看一次（“显示恢复卡…”，先弹一句“周围没有别人吧？”）。不是保管设备的电脑上没有这个按钮（它没有根钥匙）。
5. “存成文本文件…”：选位置，存一个 `.txt`，提示“打印或抄下以后，把这个文件删掉，也要清空废纸篓”。

### 6.3 保管设备（身-3）

- 默认第一台电脑是保管设备。
- 让另一台电脑也做保管设备：在那台电脑上用恢复卡（§6.6），勾上“这台电脑也保管根钥匙”。
- 让这台电脑不再保管：“我的设备”里本机那一行，“不再保管根钥匙…”。弹确认：“这台电脑上不再有根钥匙。以后加电脑、作废电脑、改名字，要在别的保管设备上做，或者用恢复卡。恢复卡在你手里吗？”→ 删掉 `#person/root`。恢复卡没抄好时这个按钮不可用。
- 为什么不在卡里写“谁是保管设备”：那是你自己的事，不该告诉别人。

### 6.4 现有身份升上来（身-10）

**第一次启动这一版时**，主进程：
1. 用 `accounts_with_prefix("")` 找出所有以 `/#identity` 结尾的账户（只读属性，不弹提示），取出工作区编号；对着 `workspaces/*/.workspace.json` 找到工作区的名字；找不到工作区的（工作区已经删了，钥匙残留）跳过。
2. 读出每把种子，算出公钥和指纹；同一把钥匙在几个工作区里的，合成一项。
3. 一项都没有 → 什么都不做（照旧“你还没有身份”）。
4. 有 → 外壳弹一次提示（§0.3 甲）：

> **你的身份要升级一下**（两分钟）
> 以后你的身份不再属于某一个工作区，几台电脑可以用同一个身份。你以前签的章、发的书都继续有效，别人什么都不用做。
> 〔现在升级〕〔以后再说〕

**升级的几步**（“我的身份”页里一步一屏）：
1. **选根钥匙**（只有一把时跳过这一步）：列出每把钥匙：“指纹 …，在工作区 A、B 里”。选一把做你的身份。推荐选签过最多东西的那一把——这里没法替你判断，就写一句“选你发书、发插件用的那一把；别人通讯录里存的多半是它”。
2. **名字和单位**：照当前工作区里的填好，可以改。
3. **恢复卡**：§6.2。这一步必须做完（“以后再抄”在升级里没有：恢复卡是升级的一部分）。
4. 主进程：把选中的种子写进 `#person/root`；生成本机的两把设备钥匙；没选中的每把旧钥匙各签一张换钥声明（`reason: merged`，指向选中的根）；做出 `me.odid`（序号 1，带本机设备证和这些换钥声明）；写 `upgrade.json`。
5. 读回 `#person/root` 核对一遍，和选中的公钥一致。
6. 一致才删掉所有 `<工作区编号>/#identity`。任何一步失败，什么都不删，下次可以重来。
7. 每个工作区下次被打开时记下主人（§5.3）。

**效果：**
- 你的指纹不变（选中的那一把）。别人通讯录里存的你的卡、订阅你的书的人、`.publishers.json` 里记的你的插件，全部原样有效。
- 用另一把旧钥匙签过的东西：别人那里通过换钥声明连上（身-14 第二行，要他们确认一次）；你自己这里算“你签的”（§7.3）。

### 6.5 配对一台新电脑（身-6，§0.4 甲）

在**新电脑**上：
1. 设置 → 我的身份 → “这台电脑加入我已有的身份” → “和我的另一台电脑配对”。
2. 填这台电脑的名字（默认取 macOS 的电脑名）。主进程生成两把设备钥匙，写 `device.json`（`root: null`），存出 `<电脑名>.odpair`（你选位置），大字显示核对码（4 组）。页面停在“等另一台电脑同意”。

在**保管设备**上：
3. 设置 → 我的身份 → 我的设备 → “加入一台电脑…” → 选那个 `.odpair` 文件。
4. 显示：“电脑名：…”“核对码：XXXX XXXX XXXX XXXX”，问“和那台电脑屏幕上的完全一样吗？”〔一样，同意〕〔不一样〕。
5. 同意 → 根钥匙签设备证，卡的序号加一，存出新的身份卡（你选位置，默认文件名 `<名字>.odid`）。

回到**新电脑**：
6. 点“打开另一台电脑给的身份卡…”，选这张卡。主进程核对：卡验得过、里面有这台电脑的设备证。对 → 写 `me.odid`、`device.json.root`。完成，显示“这台电脑已经加入 某某 的身份”。
7. 新电脑不是保管设备。

### 6.6 用恢复卡加入、或者恢复（身-6 第 4 点、身-11）

在新电脑（或重装过的电脑）上：设置 → 我的身份 → “这台电脑加入我已有的身份” → “用恢复卡”。
1. 输入 13 组恢复码（§4.8 的容错）。
2. 显示恢复出来的指纹（和名字，如果这台电脑见过这张卡），问“是这个身份吗？”。
3. 选一个：“打开我的身份卡…”（推荐：从别的电脑导出的最新的卡，里面有全部设备和作废单）或“没有身份卡，从头做一张”。后者会提醒：“别的电脑上加过的设备、作废过的设备，这张新卡里没有；以后拿到老卡时会合并。”
4. 勾选“这台电脑也保管根钥匙”（默认不勾，身-6）。
5. 主进程生成本机设备钥匙，用根钥匙签设备证，卡的序号加一；不勾保管就把根钥匙从内存里清掉、不写钥匙串。
6. 提示：“把这张新卡导出来，拿到你别的电脑上打开（合并），它们才知道有这台新电脑。”（阶段 5 以后自动。）

### 6.7 作废一台设备（身-12）

在保管设备上（或用恢复卡，同 §6.6 的第 1、2 步，用完不留）：“我的设备” → 那一行 → “作废这台电脑…”：
- 选“从什么时候起作废”：〔现在〕〔从某一天起〕（丢的那天）。
- 原因：丢了 / 被偷了 / 不用了。
- 确认文字：“作废以后，这台电脑从 {时间} 起签的东西都不认；它再也不能用这个身份签名。作废不能撤销：找回来要重新配对。”
- 主进程签作废单，卡序号加一。提示“把新的身份卡导出来，给你的其他电脑和联系人”。
- 不能作废本机（要作废本机，在别的电脑上做）。

被作废的电脑拿到这张卡（合并时）：它看到自己被作废了，`Sealer` 一律拒绝（`deviceRevoked`），“我的身份”页顶上显示“这台电脑已经作废”。

### 6.8 换根钥匙（身-13）

在保管设备上（或用恢复卡）：“我的身份” → “更多” → “换一把根钥匙…”。说明：“只在怀疑根钥匙泄露、或者保管设备丢了的时候做。换了以后，你的联系人和订阅你的人要确认一次。”
1. 选原因（怀疑泄露 / 保管设备丢了）。
2. 生成新根钥匙；**新的恢复卡**（§6.2，必须抄好才能往下）。
3. 旧根钥匙签换钥声明；新根钥匙给每台**没作废的**设备重新签设备证（设备钥匙不变，所以每台电脑都不用重新配对）；新卡的 `previous` 带上全部旧声明，序号从 1 重新开始（新的根，新的序号）。
4. 钥匙串里 `#person/root` 换成新的；旧的根钥匙丢掉。
5. 其他保管设备手里还是旧根：它们拿到新卡后变成“不是保管设备”，要保管就再用新恢复卡。
6. 提示把新卡发给联系人。

### 6.9 改名字

在保管设备上：名字、单位可以改；卡序号加一。不是保管设备时这两格是只读的，旁边写“在保管设备上改”。（现实里改身份证上的名字也要去办证的地方。）

### 6.10 删除身份（身-15 的一部分）

保留现在的“删除身份”（`identity.delete`），改到主进程：删掉身份文件夹和 `#person/root`、`#device/*`；工作区的主人不改（记录照旧）。确认文字照旧，再加一句“如果别的电脑还在用这个身份，它们不受影响；要停掉它们，先作废”。

根钥匙和恢复卡都丢了：这个身份结束（身-15），就是“删除身份”再“建立身份”。别人那里按 §7.4 第三行处理。

---

## 7. 签名的统一写法和验法（身-7、身-27）

### 7.1 签名块：`signature.json` 第 2 版

```json
{
  "format": 2,
  "as": "<出版者的根指纹：本人，或单位>",
  "at": 1795600000000,
  "device": { "signed": "…", "signature": "…" },
  "member": { "signed": "…", "signature": "…" },
  "card": { "format": 2, "signed": "…", "signature": "…" },
  "orgCard": { "format": 2, "signed": "…", "signature": "…" },
  "publisher": "张三",
  "signature": "<设备签名，128 位十六进制>"
}
```

| 键 | 必须 | 内容 |
|---|---|---|
| `as` | 是 | 以谁的名义签：本人的根指纹，或单位的根指纹 |
| `at` | 是 | 签名时间（设备自己写的） |
| `device` | 是 | 签名设备的设备证 |
| `member` | 以单位名义时 | 成员证 |
| `card` | 是 | 签名人（本人）当时最新的身份卡 |
| `orgCard` | 以单位名义时 | 单位当时最新的身份卡 |
| `publisher` | 否 | 显示用的名字，**不在签名之内**（同第 1 版） |
| `signature` | 是 | 设备签名钥匙的签名 |

**签的原文：**

```
onedesk-sig/2
as <as>
at <at>
device <设备编号>
member <成员证 id>            ← 只有以单位名义时
<内容的原文>
```

“内容的原文”不变：资源包是 `onedesk-package/2` 那一段、插件包是 `onedesk-plugin/1` 那一段、签章是 `onedesk-stamp/1` 那一段。也就是说，第六章身-27 说的“域名字符串升到 /2”，落成外面包一层 `onedesk-sig/2`：内容的写法一个字不改，旧的 `…/1` 签名照样能验，新签名多了“以谁的名义、哪台设备、什么时候”。

**为什么签名块里带整张身份卡：** 作废单、换钥声明这些消息就跟着每一份东西走了，没有服务器也能传到别人那里。偷了电脑的人当然可以带一张旧卡，但收到的一方会把每次见到的卡合并起来（§4.6），只要从你任何一台好的电脑收到过一次新卡，作废就生效。

**向后兼容：**
- 第 1 版 `signature.json` 继续能读、能验（R7）：公钥当根，按“根钥匙直接签”（身-17）。
- 阶段 1 的 OneDesk 读到第 2 版：说“这个文件的签名是更新的 OneDesk 才认得的写法，请先更新”（阶段 1 已经写好的 `tooNew`，`sigfile.rs:83-87`）。
- 资源包、插件包的格式版本**不变**（资源包仍是第 2 版、插件包没有版本号），变的只是 `signature.json` 自己的 `format`。

### 7.2 验法（格式库 `seal::verify`，一份，所有地方用）

```rust
pub struct Known<'a> { pub cards: &'a [Card] }   // cards this side already has (merged per root)
pub enum Verdict {
    Unsigned,
    Valid(Signer),
    Invalid { why: Reason },
}
pub struct Signer {
    pub root: String, pub root_key: String,        // who: `as` (the person, or the organisation)
    pub person: String, pub person_name: String,   // the person whose device signed
    pub device: String, pub device_name: String,
    pub org: Option<String>,                       // `Some` when signed in an organisation's name
    pub at: i64,
    pub direct: bool,                              // format 1: the root signed directly
    pub revoked_later: bool,                       // §0.5: the device (or membership) was revoked after `at`
}
pub fn verify(sigfile: &[u8], content: &[u8], what: Action, known: &Known) -> Verdict;
```

按顺序查，有一条不过就是 `Invalid`：

| # | 查什么 | 不过时的 reason |
|---|---|---|
| V1 | `format` 是 1 或 2；结构齐全 | `tooNew` / `badJson` / `schema` |
| V2 | 设备证是人的根钥匙签的；`card` 的根和设备证的根是同一个；`card` 本身验得过 | `badSignature` |
| V3 | 本人名义：`as` 等于设备证的根。单位名义：成员证是 `as` 这个单位的根签的、成员是设备证的根、`orgCard` 的根是 `as` | `badSignature` |
| V4 | 设备签名盖得对 | `badSignature` |
| V5 | `at` 不早于设备证的 `since`；单位名义时在成员证的有效期内，`may` 包含这件事（插件包、资源包是 `publish`，签章是 `stamp`，来件是 `letters`） | `notMember` / `memberExpired` |
| V6 | 把 `card`（和 `orgCard`）与 `known` 里同一个根的卡合并，查作废单：这台设备（成员证）在 `at` 时已经作废 | `revokedDevice` |
| V7 | 作废在 `at` 之后：**有效**，但 `revoked_later = true`（§0.5 甲：由用的一方决定多严） | — |

`Unsigned`：没有 `signature.json`（签章：没有签名）。

### 7.3 “这是谁”：`signed_by` 改成按根指纹

`SignedBy.known` 的四个值不变，判断改成看**根指纹**：
- `self`：根是我的根，或者在我的卡的 `previous` 里（升级时并进来的旧身份、换钥前的旧根），或者是这个工作区 `identity` 表里那把旧钥匙。
- `checked` / `unchecked`：通讯录里有这个根指纹的联系人。
- `unknown`：没有。

`SignedBy` 多几个可选字段（§12.3）：签名的设备名、以单位名义时的单位名和经办人、`note`（`revokedLater`、`direct`、`rotated`）。界面上：
- 本人签：“张三 签的（已核对）· 办公室的 MacBook”
- 单位签：“OneDesk 签的（经办人：张三）”（身-22）
- 带 `revokedLater`：后面加一句“签名的那台电脑后来作废了”。

### 7.4 别人那里怎么看待钥匙变了（身-14）

这一节是“收到别人的东西时”的规矩，写在内核（通讯录、资源包、来件）和主进程（插件出版者）里，用同一个判断 `identity::relation(old_root, card) -> Relation`：

| 情况 | `Relation` | 结果 |
|---|---|---|
| 同一个根；多了设备、作废了设备 | `Same` | 自动接受：合并卡，不打扰 |
| 根变了，有一条换钥声明链从旧根连到新根 | `Rotated` | **提示并等确认一次**。确认之前新根签的东西显示“未核对”，旧的订阅不断 |
| 根变了，没有声明 | `Other` | 不自动接受；只有用户自己核实后手动改认（下面每处写了在哪改认） |

**通讯录（身-18、身-19）：**
- 导入一张第 2 版的卡：
  - 根指纹已有联系人：卡验得过就合并（§4.6），名字按序号采用。“已核对”不变。
  - 卡的 `previous` 里有某个已有联系人的根（他换了钥匙）：弹“{名字} 换了钥匙，有旧钥匙签的证明。确认以后，旧钥匙签的东西照旧认，新钥匙签的东西也认作是 TA 的。”〔确认〕〔不确认〕。确认 → 建一个新联系人（新根），**继承旧联系人的“已核对”**，旧联系人的 `body.replacedBy` 记新根；页面上旧联系人显示“已换钥 → 新的卡”。不确认 → 新联系人照常建，“未核对”，两个之间不连。
  - 都不是：照现在新建，“未核对”。
- 导入第 1 版的卡：照现在（身-17）。
- 收到书或来件时自动记下（`source: package`）：从签名块的 `card` 里取，照上面的规矩合并；**换钥的情况不弹框**，只记成“未核对”，等用户下次导入卡或在联系人页上确认。
- 联系人详情多显示：设备列表（名字、从何时起、作废了的标“已作废”）、换过的钥匙。
- `core:contact` 的 `body` 加 `serial`（见过的最大序号）、`replacedBy`（可选）；`card` 存合并后的卡。不改库结构（`body` 本来是 JSON）。

**资源包的更新（副本）：** `copies.publisher_key` 记根公钥。新包的根和它：
- 相同 → 照旧。
- `Rotated` → 导入确认框里写“出版者 {名字} 换了钥匙（有旧钥匙的证明）”，要勾“我知道了”才能导入；导入后 `publisher_key` 换成新根。
- `Other` → 照旧 `otherPublisher`（阶段 1 的规矩，书不能被别人顶替）。改认的办法照旧是“把这份副本删掉再导入”，这一阶段不加新入口。

**插件的出版者：** §8.4。

---

## 8. 签章、资源包、来件、插件包跟着改（第六章 §8）

### 8.1 统一的写

内核所有要签名的地方都用 `Inner::sealer()`（§5.4），格式库写第 2 版 `signature.json`：

| 东西 | 改成 | 代码位置 |
|---|---|---|
| 签章 | 设备签，签名块存进 `stamps.seal`（不带 `card`：库里的东西用本机的卡验）；`signer_key` 记**根公钥**，`signature` 为空 | `stamps.rs:204`、`:221-248` |
| 资源包、重印 | `signature.json` 第 2 版 | `packages.rs:261` |
| 来件、回件 | 同上；**不加密**（阶段 6） | `letters.rs:246` |
| 插件包（程序书构建、安装试用） | 同上 | `pluginbuild.rs:135-137` |
| `onedesk-plugin sign`（新） | 同上；官方插件以单位名义（§11.4） | `crates/host/src/bin/onedesk-plugin.rs` |

`publisherName`（资源包）、`publisher`（`signature.json` 的显示名）取签名人的名字；以单位名义时取单位名。

### 8.2 统一的读

| 东西 | 验 | 现在的“同一个出版者”比什么 → 改成比什么 |
|---|---|---|
| 签章 | 有 `seal` 用 `seal::verify`（`known` = 本机的卡 + 通讯录里这个根的卡）；没有就照旧第 1 版 | — |
| 资源包、来件、回件 | `formats::package::read` 里调 `seal::verify` | 公钥 → 根公钥（第 1 版取 `publicKey`，第 2 版取 `Signer.root_key`）。`copies.publisher_key`、`letters.peer_key`、`letter_replies.from_key` 列不改，存的值从此是根公钥 |
| 插件包 | `formats::plugin::verify_files` 里调 `seal::verify` | §8.4 |

**不需要改资源包的格式版本**（§7.1 末）。内核里判断“是不是自己的包”（`ownPackage`，`packages.rs:401`）改成：根是自己的（§7.3 的 `self`），或者 `publisher` 是本工作区编号（现状）。

来件的收件人 `to` 存的是指纹：从此是**根指纹**。现有的联系人都是旧钥匙的指纹，升级后就是根指纹（身-10），所以不用转换。

### 8.3 `.publishers.json` 第 2 版：从“一把公钥”升成“根指纹”

```json
{
  "format": 2,
  "plugins": {
    "com.example.todo": {
      "root": "38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE",
      "rootKey": "（64 位十六进制）",
      "name": "张三",
      "since": 1795600000000,
      "firstVersion": "0.1.0",
      "unsignedUpTo": "0.0.9",
      "card": { "format": 2, "signed": "…", "signature": "…" },
      "history": [ { "root": "…", "until": 1795700000000, "how": "rotated" } ]
    }
  },
  "prefixes": {
    "com.example": { "root": "…", "rootKey": "…", "since": 1795600000000, "firstPlugin": "com.example.todo" }
  }
}
```

- `card`：这个出版者最新的卡（每次装它的新版都合并一次），用来查作废（V6）。
- `history`：换过的根（换钥确认过的 `rotated`、手动改认的 `accepted`）。
- `prefixes`：§8.5。
- **从第 1 版升上来**（主进程第一次读到 `format: 1`）：每一项 `rootKey = publicKey`，`root = fingerprint(publicKey)`，其余照抄；然后按 §8.5 补 `prefixes`。这样做是对的，因为身-10 让每个人现有的钥匙直接升为根钥匙：阶段 1 记下的公钥，就是那个人阶段 2 的根公钥（阶段 1 设计 §4.9）。
- 写完 `format: 2` 之后再降回阶段 1 的 OneDesk：它读不了第 2 版，会照阶段 1 的规矩从索引重建一份第 1 版（`crates/host/src/publishers.rs:68`）。不支持降级，但也不会坏。

### 8.4 插件安装的规则表（阶段 1 §4.5 的新版）

“签名”一列现在取 `seal::verify` 的结果，出版者 = `Signer.root`。按顺序查，第一条成立的就是结果。**黑体**是这一阶段新加或改了的：

| # | 情况 | 结果 | reason / `publisher` |
|---|---|---|---|
| 1 | 编号是随应用安装的插件的编号 | 拒绝 | `builtinPlugin` |
| 2 | 签名不对（V1–V6 有一条不过） | 拒绝 | `badSignature`、`tooNew`、**`revokedDevice`、`notMember`、`memberExpired`** |
| **3** | **编号的前缀有主人 P（§8.5），而包没签名，或者包的根既不是 P、也没有换钥声明连到 P** | 拒绝 | **`prefixOwner`**（带 P 的名字和指纹） |
| 4 | 有记录，包没签名 | 拒绝 | `signedBefore` |
| **5** | **有记录（根 R），包的根 N 和 R 是 `Rotated`** | 能装，但确认框要勾“我知道出版者换了钥匙”；装好后记录换成 N，R 进 `history` | **`rotated`** |
| 6 | 有记录，根 N ≠ R，`Other` | 拒绝。确认框里多一个次要按钮“我已核实，改认这个出版者…”（§13.4） | `otherPublisher` |
| 7 | 有记录，根相同 | 装 | `same` |
| 8 | 没有记录，签名有效 | 装；记下根 | `first` / `firstSigned` |
| 9 | 没有记录，没签名，代请求，请求者不是随应用安装的 | 拒绝 | `unsignedRequest` |
| 10 | 没有记录，没签名，本机（或插件市场代请求） | 装，“未签名”横幅 | `unsigned` |

- 签名带 `revoked_later`（§0.5 甲）：照常判断，但确认框多一行警示“签名的那台电脑已经作废，签名时间没法证实”，而且**不自动切换**（§8.6）。
- 自己的根（§7.3 的 `self`，包括升级时并进来的旧钥匙）之间算“相同”，不算 `Rotated`：自己的旧身份签的插件，新身份签的新版直接接上。
- 第 6 条的“改认”：`AppInstallParams.acceptRoot`（§12.2）带上 N；主进程核对它就是副本的根，才装；记录换成 N，R 进 `history`（`how: accepted`），审计里记一笔。
- **手工复制进插件文件夹的版本**：按第 2、3、4、6 条判断加载不加载（同阶段 1）；第 5 条（换了钥匙）**不加载**，原因 `rotated`，要用户从安装框装一次来确认。

### 8.5 编号前缀属于出版者（插-19）

- 前缀是编号的前两段：`org.onedesk.book` → `org.onedesk`。编号不足三段的（没有“前缀之后”的部分）不受这条约束。
- **前缀的主人**：
  - 随应用安装的插件的前缀：主人是**官方发行身份**（§11.3）。从内置清单算出来，不写进 `.publishers.json`，主进程和内核里也不写死任何前缀（硬性规则 1）。
  - 其他前缀：第一个**签了名**装进来的插件的根，记进 `prefixes`（只记签了名的；没签名的插件不占前缀）。
  - 从第 1 版升上来时：按已有记录算，同一个前缀下有两个不同的根，这个前缀不记，写一行日志（同阶段 1 §4.4 的做法）。
- 规则表第 3 条拒绝的，确认框写：“{前缀}.* 这一组编号属于 {名字}（{指纹}）。这个包不是它签的，不能安装。”
- **已经装着的**、同一前缀下不是主人签的版本（比如阶段 1 装的没签名的官方外置插件）：**照常加载**，只是以后不能再装这样的新版。理由同阶段 1 §13 第 7 条：不因为升级把正在用的插件停掉。
- 阶段 1 §0.2 的规矩（随应用安装的编号只能随 OneDesk 更新）**保留**，不并进前缀规则：两条都留，第 1 条先查。
- 发行处上架时也查前缀（服-9、服-13），那是阶段 8。

### 8.6 自动切换的四个条件（插-18）跟着改

“同一个出版者”改成“**根相同**”（自己的旧根算相同）。此外：
- 新版签名带 `revoked_later` → 不自动切换。
- `Rotated` 的新版 → 不自动切换（要用户在安装框里确认，§8.4 第 5 条）。

### 8.7 索引 `.index` 升到第 3 版

`StoredSigning`（`crates/kernel/src/publishers.rs:63-80`）加可选的 `root`、`rootKey`、`device`、`deviceName`、`org`、`revokedLater`、`direct`。`version: 2` 的索引读到时整个作废重扫（同阶段 1 的处理）。

---

## 9. 操作者带人和设备（身-9、核-12）

- `Actor::User` 改成 `Actor::User { who: Option<Who> }`，`Who { root: String, device: String }`（两者都是 32 位小写十六进制，指纹去掉空格和大小写）。
- 写成文字：有身份 `user:<根>/<设备>`；没有身份（这台电脑没有人的身份，或者还没升级）照旧 `user`。
- 工作进程打开工作区时定下 `who`（`me.odid` + `device.json`）；身份变了（建立、升级、配对完成）重新读。
- 这串文字照旧存进 `revisions.actor`、`audit.actor`、`stamps.actor`、`stamp_log.actor`。**不改库结构**：列本来就是文字。已有的 `user` 不改。
- **外壳显示**：新加一个小函数 `actorLabel(actor)`（`src/workbench/util/actor.ts`），按顺序：`user:<根>/<设备>` → 根是自己 → “我 · 设备名”；根是联系人 → “联系人名 · 设备名”；都不是 → “指纹前两组 · 设备编号前两组”。`user` → “我”（和现在的意思相同）。`plugin:…`、`ai:…`、`core` 照现在。用在信息面板的历史（`info-panel.tsx:108`）和审计页的“操作者”列、筛选下拉（`audit-page.tsx:55`、`:97`）。设备名从工作进程的 `identity.get` 里拿（§12.3 的 `devices`）。
- 插件经宿主接口读到的历史里，`actor` 照样是这串文字（插件不该去解析它；`docs/plugins/spec.md` 写明“操作者的写法只供显示”）。
- 操作者“对账”：阶段 5。

---

## 10. 加密给别人（身-25、身-26；这一阶段只做出能力）

### 10.1 做法

- 照 HPKE（RFC 9180）的基本模式：KEM 用 DHKEM(X25519, HKDF-SHA256)，KDF 用 HKDF-SHA256，加密用 ChaCha20-Poly1305。不自己发明。
- 一份东西：生成一把一次性的 32 字节**内容钥匙**，用它加密内容（ChaCha20-Poly1305，钥匙只用一次，随机数取全 0）；再把内容钥匙用 HPKE 分别加密给收件人身份卡上**每一台没作废的设备**的收信钥匙。`info` = `onedesk-envelope/1`，`aad` = 设备编号。
- 收件的一方：用本机 `#device/box` 打开给自己的那一份，得到内容钥匙，解开内容。
- 发出之后对方才添的设备打不开这一份（身-26）：到阶段 5，来件经对方自己设备之间的对账送到新设备，不需要重发。

### 10.2 信封格式（格式库 `envelope`）

一个 zip（只存储，同资源包的写法），两个条目：

| 条目 | 内容 |
|---|---|
| `envelope.json` | `{ "format": 1, "suite": "x25519-hkdf-sha256-chacha20poly1305", "to": [ { "device": "<设备编号>", "root": "<收件人根指纹>", "enc": "<64 位十六进制>", "key": "<96 位十六进制：加密后的内容钥匙>" } ] }` |
| `data` | 加密后的内容（原样字节） |

- 信封本身**不签名**：谁寄的由外面的签名管（阶段 6 的来件：先封信封，再对信封签名）。
- 格式库接口：`envelope::seal(recipients: &[BoxRecipient], plaintext: &[u8]) -> Vec<u8>`；`envelope::open(bytes, device: &str, opener: &dyn BoxOpener) -> Result<Vec<u8>, FormatError>`。私钥不进格式库：`BoxOpener` 由内核用钥匙串实现（同 `Signer` 的做法）。
- 内核：`Inner::box_opener()`；不加任何协议方法、宿主接口（没有用的地方，原-18）。阶段 5、6 用的时候再加。

### 10.3 测试

- RFC 9180 附录 A 里这一组算法的官方测试向量，逐字对得上。
- 加密给 3 台设备，每台都能打开；第 4 台（不在里面）打不开；改一个字节打不开；换掉 `to` 里的设备编号打不开（`aad` 不对）。

---

## 11. 单位和成员证（身-20 到身-24、插-16）

### 11.1 单位（这一阶段做的，§0.6 甲）

- “我的身份”页 → “我掌印的单位” → “新建单位…”：填名字。主进程生成单位根钥匙（`#org/<指纹>/root`），单位的卡（`kind: org`，没有设备）存到 `orgs/`，**显示单位的恢复卡**（§6.2，必须抄好）。
- 同时给**你自己**签一张成员证（`may: ["publish", "stamp", "letters"]`，`until: null`），存进 `memberships/`。
- 单位详情：名字、指纹、“导出单位的身份卡”、“显示恢复卡…”、成员（这一阶段只有你自己）。
- 别的电脑掌印：在那台电脑上用单位的恢复卡（“我掌印的单位” → “用恢复卡加入…”）。

### 11.2 以单位名义签名（身-22）

- 签名块带 `member`、`orgCard`，`as` 是单位的根（§7.1）。读者看到“OneDesk 签的（经办人：张三）”；出版者是单位，不随经办人变。
- 这一阶段**只用于插件包**：`onedesk-plugin sign --as <单位指纹>`（§11.4）；程序书构建的插件，编号前缀属于你所在的某个单位（§8.5）、而你的成员证有 `publish` 时，自动以单位名义签（不加选项，原-18）。签章、资源包、来件以单位名义签：格式和验法已经支持，入口到阶段 7 再做。

### 11.3 官方发行身份（身-24）

- 就是一个单位身份（§0.7）。它的卡（只有公开部分）放在仓库 `crates/host/official.odid`，主进程编译时带进去（`include_bytes!`）。
- 主进程用它做三件事：内置插件的出版者显示为它（插-19）；随应用安装的插件的前缀归它（§8.5）；阶段 3 的发行清单、应用更新验它。
- 这个文件**还不存在**的时候（开发期间、你建好官方单位之前）：内置前缀不预留（等于阶段 1 的行为），主进程日志写一行“没有官方身份”。测试里用测试时现生成的官方身份。
- 你在“用过”里建好官方单位、导出它的卡以后，由开发会话把卡放进这个位置、重新构建（§15 第 8 步、§18 第 5 件）。

### 11.4 官方插件签名（插-16）

- `onedesk-plugin` 加一个子命令：

```
onedesk-plugin sign <包文件.odplugin> [--as <单位指纹>] [--dev]
```

  - 读包、把 `signature.json` 换成第 2 版签名块、原地写回（先写临时文件再改名）。
  - 用**正式版 OneDesk** 的身份（数据目录 `~/Library/Application Support/onedesk/identity/`、钥匙串服务 `onedesk`）；`--dev` 用开发版的。macOS 第一次会问“onedesk-plugin 想使用钥匙串里的…”，点“始终允许”。
  - `--as`：以这个单位的名义签（本机要有这个单位的成员证，`may` 有 `publish`）。
- `pnpm plugin:pack <目录>` 加签名一步：打包后调 `onedesk-plugin sign`。规则：编号前缀是官方前缀（按 `crates/host/official.odid` 和内置插件的前缀算）→ 以官方单位名义签；否则以本人名义签。签不了（没有身份、没有成员证）→ **失败并说明原因**；加 `--unsigned` 才出不签名的包（给没有钥匙的人本机测试用）。
- `pnpm plugin:pack-all` 同样。

### 11.5 拆到阶段 7 之前的

给别人发成员证（导入对方的卡、选权限和有效期、存出成员证文件给对方）；对方导入成员证；作废成员证（单位的作废单，`target: member`）；单位身份卡上的成员公示。格式和验法这一阶段已经做完并有测试（§14），到时只是加界面。

---

## 12. 协议的改动

全部记进 `docs/decisions.md`（§16.2），改完 `pnpm gen:types`。

### 12.1 主进程的新方法（外壳 → 主进程，`app.*`）

| 方法 | 参数 | 返回 | 说明 |
|---|---|---|---|
| `app.identity` | — | `AppIdentity` | 这台电脑上的身份全貌（§12.3） |
| `app.identityCreate` | `{ name, org? }` | `AppIdentity` | §6.1 |
| `app.identityUpgradePlan` | — | `UpgradePlan` | §6.4 第 1–2 步：有哪些旧钥匙、在哪些工作区 |
| `app.identityUpgrade` | `{ root, name, org? }` | `AppIdentity` | §6.4 第 4–6 步。**恢复码确认之后**才能调（见下一行），否则 `invalid/recoveryNotConfirmed` |
| `app.recoveryCode` | `{ of?: 根指纹 }` | `RecoveryCard` | 显示恢复卡（人或单位）；只在保管设备上；升级中途用的是暂存的那把 |
| `app.recoveryConfirm` | `{ of?, answers: { [组号]: 文字 } }` | `{ ok }` | §6.2 第 2 步 |
| `app.recoveryExport` | `{ of?, path }` | — | 存成文本文件 |
| `app.identityRename` | `{ name?, org? }` | `AppIdentity` | 只在保管设备上（`invalid/notCustodian`） |
| `app.identityExportCard` | `{ of?, path }` | — | 导出自己（或单位）的卡 |
| `app.identityOpenCard` | `{ path }` | `AppIdentity` | 打开自己的卡：配对回执（§6.5 第 6 步）、别的电脑的新卡（合并）。不是自己的 → `invalid/notMine` |
| `app.pairRequest` | `{ deviceName, path }` | `{ check }` | §6.5 第 2 步 |
| `app.pairInspect` | `{ path }` | `PairInspect` | §6.5 第 4 步 |
| `app.pairAdmit` | `{ path, check, cardPath }` | `AppIdentity` | §6.5 第 5 步；`check` 是用户看到的核对码，和文件算出的不同 → `changedSinceInspect` |
| `app.recoveryJoin` | `{ code, cardPath?, custodian, deviceName }` | `AppIdentity` | §6.6；码错 → `invalid/badRecovery`（`params.group`） |
| `app.deviceRevoke` | `{ device, at, reason, code? }` | `AppIdentity` | §6.7；不是保管设备时带恢复码 |
| `app.deviceRename` | `{ device, name }` | `AppIdentity` | 改设备名就是重签设备证（保管设备上） |
| `app.custodianLeave` | — | `AppIdentity` | §6.3 |
| `app.identityRotate` | `{ reason, code? }` | `AppIdentity` | §6.8；分两步：先 `app.recoveryCode` 看新卡（暂存），确认后再调它 |
| `app.identityDelete` | — | — | §6.10 |
| `app.orgCreate` | `{ name }` | `AppIdentity` | §11.1 |
| `app.orgJoin` | `{ code, cardPath }` | `AppIdentity` | §11.1 末 |

身份变了以后，主进程给每个工作进程发通知 `identity.changed`（工作进程重读身份文件夹，§5.4），给外壳发 `app.identityChanged`。

### 12.2 改了的方法

- 工作进程 `identity.get`：返回 `WorkspaceIdentity`（§12.3），不再是 `IdentityInfo`。
- 工作进程的 `identity.create`、`identity.update`、`identity.delete`、`identity.exportCard`：**去掉**（搬到主进程）。
- `contact.importCard`：认第 2 版的卡；返回 `ContactImportResult` 加 `rotated: Option<RotationAsk>`（§7.4：有换钥要确认时，带上旧联系人和新根）。
- 新 `contact.confirmRotation`：`{ old: 联系人编号, card: 新卡 }` → 建新联系人、继承“已核对”。
- `AppInstallParams` 加 `acceptRoot: Option<String>`（§8.4 第 5、6 条）。
- 新的 reason（`invalid` 之下）：`noPerson`、`notUpgraded`、`notJoined`、`deviceRevoked`、`notCustodian`、`notMine`、`badRecovery`、`recoveryNotConfirmed`、`revokedDevice`、`notMember`、`memberExpired`、`prefixOwner`、`rotated`。`noIdentity` 改名为 `noPerson`（外壳文字跟着改，意思是“先在‘我的身份’建立身份”）。

### 12.3 新的类型（`crates/protocol/src/lib.rs`）

```rust
pub struct AppIdentity {
    pub person: Option<PersonInfo>,
    pub this_device: Option<DeviceInfo>,      // also while waiting to be admitted (root none)
    pub waiting: bool,                         // a pairing request is out
    pub upgrade: bool,                         // old keys are waiting to be upgraded (§6.4)
    pub revoked: bool,                         // this device was revoked
    pub orgs: Vec<OrgInfo>,
}
pub struct PersonInfo {
    pub name: String, pub org: String, pub fingerprint: String, pub root_key: String,
    pub serial: u64, pub updated_at: i64,
    pub custodian: bool, pub recovery_confirmed: bool,
    pub devices: Vec<DeviceInfo>,
    pub previous: Vec<PreviousRoot>,
}
pub struct DeviceInfo { pub id: String, pub name: String, pub since: i64, pub revoked_at: Option<i64>, pub this_one: bool }
pub struct PreviousRoot { pub fingerprint: String, pub at: i64, pub reason: String }
pub struct OrgInfo { pub name: String, pub fingerprint: String, pub custodian: bool, pub may: Vec<String> }
pub struct UpgradePlan { pub keys: Vec<LegacyKey> }
pub struct LegacyKey { pub fingerprint: String, pub workspaces: Vec<String> }
pub struct RecoveryCard { pub name: String, pub fingerprint: String, pub groups: Vec<String>, pub made_at: i64 }
pub struct PairInspect { pub device_name: String, pub check: String }
pub struct WorkspaceIdentity {
    pub person: Option<PersonInfo>,            // as the worker read it
    pub owner: Option<String>,                 // this workspace's owner (root fingerprint)
    pub legacy: Option<IdentityInfo>,          // the identity row from before stage 2
    pub owner_is_me: bool,
}
```

`SignedBy` 加可选的 `device_name`、`org_name`、`via`（经办人）、`note`。`PluginSigning` 加可选的 `root`、`device_name`、`org_name`、`note`。`InstallPreview.publisher` 多两个值 `rotated`、`otherPublisher`（后者带 `canAccept: true`）。

---

## 13. 页面

“我的身份”页（`src/workbench/pages/identity-page.tsx`）改成主进程的身份 + 工作区的通讯录两部分。只用现有的基础组件（`Section`、`FormField`、`Button`、`Banner`、`Badge`、`Dialog`、`Table`），不写新样式（硬性规则 3）。文字放 `src/workbench/i18n/` 和中文、日文语言插件；**这一页的文字和 §7.3、§8.4 的签名说明都属于受保护的组**（插-21，加进 `src/workbench/i18n/protected.ts`）。

### 13.1 页面的几种样子

**A. 还没有身份**（照现在，多一个入口）：
- “你还没有身份” + 名字、单位、〔建立我的身份〕
- 〔这台电脑加入我已有的身份〕→ 两个选择：〔和我的另一台电脑配对〕〔用恢复卡〕

**B. 有旧身份要升级**：顶上一条横幅“你的身份要升级一下（两分钟）”〔开始〕，下面照 A 以外的样子显示旧身份（只读）。

**C. 有身份**（自上而下）：
1. 横幅（有才显示）：“你还没有抄下恢复卡”〔现在抄〕；“这台电脑已经作废”；“这个工作区原来的身份是 某某，不是你”。
2. **我**：名字、单位、指纹（大字，旁边“别人导入你的身份卡时，把它念给对方听”）、〔导出身份卡〕。保管设备上多〔显示恢复卡…〕；名字、单位可改。“更多”菜单：〔换一把根钥匙…〕〔删除身份…〕。
3. **我的设备**（表格）：名字、从何时起、状态（本机 / 保管根钥匙 / 已作废）、每行的“…”菜单（改名、作废这台电脑…；本机：不再保管根钥匙…）。表格下：〔加入一台电脑…〕〔打开另一台电脑给的身份卡…〕。
4. **我掌印的单位**：列表；〔新建单位…〕〔用恢复卡加入…〕。
5. **通讯录**：照现在，联系人详情多“设备”“换过的钥匙”。

**D. 在等配对**：大字核对码，“把 {文件名} 拿到你的另一台电脑上，在‘我的身份 → 我的设备 → 加入一台电脑…’里打开”，〔打开另一台电脑给的身份卡…〕〔取消配对〕。

### 13.2 恢复卡的那一屏

- 标题“你的恢复卡”；说明：“凭它能在任何电脑上找回你的身份。请抄在纸上，放在安全的地方。它丢了、又没有别的保管设备，这个身份就找不回来了。不要拍照，不要存在网盘里。”
- 名字、指纹、日期；13 组码，每行 4 组，等宽字。
- 〔我抄好了〕〔存成文本文件…〕〔以后再抄〕（升级、换钥、新建单位时没有“以后再抄”）。
- 核对那一屏：“请输入第 {a} 组和第 {b} 组”，两个输入框，〔核对〕。

### 13.3 签名的说明（资源包导入框、签章、插件确认框、插件详情）

沿用阶段 1 的位置和写法，新加的几句（中文 / 英文）：

| 情况 | 中文 | English |
|---|---|---|
| 本人，带设备名 | {name} 签的（{known}）· {device} | Signed by {name} ({known}) · {device} |
| 单位 | {org} 签的（经办人：{name}） | Signed by {org} (by {name}) |
| `revokedLater` | 签名的那台电脑后来作废了，签名时间没法证实。 | The computer that signed this was revoked later; when it signed cannot be proven. |
| `rotated`（插件、资源包） | 出版者 {name} 换了钥匙，有旧钥匙签的证明。确认以后只认新钥匙。 | The publisher {name} changed keys, with proof signed by the old key. Once you confirm, only the new key is accepted. |
| `prefixOwner` | {prefix}.* 这一组编号属于 {name}（{fingerprint}）。这个包不是它签的，不能安装。 | Ids {prefix}.* belong to {name} ({fingerprint}). This package is not signed by them and cannot be installed. |
| `revokedDevice` | 签这个包的那台电脑已经作废，不能安装。 | The computer that signed this package was revoked. It cannot be installed. |
| `notUpgraded`（任何要签名的地方） | 先在“我的身份”里完成升级（两分钟）。 | Finish upgrading your identity in “My identity” first (two minutes). |

### 13.4 “我已核实，改认这个出版者…”

只在第 6 条（`otherPublisher`）出现，次要按钮。点开：“只有你已经当面或打电话和出版者本人核实过、知道 TA 换了身份，才这样做。以后这个插件只认新的出版者 {name}（{fingerprint}）。”〔改认〕〔取消〕。

---

## 14. 测试

全部只用内存库、临时目录、内存里的钥匙保管处（硬性规则 8）；测试钥匙在测试里现生成。

**格式库**（各模块 `#[cfg(test)]` + `crates/formats/tests/`）：
- `doc`：签了再开；改 `signed` 一个字、换域名字符串、换签名人 → 打不开；`signed` 里多一个不认识的键 → 照样开得了（R3）。
- `identity`：每种单据的必填键少一个 → `schema`；设备证的 `device` 不等于 `signKey` 的指纹 → 拒。
- `card` 第 2 版：写了再读；第 1 版样本（阶段 1 的 `v1-card.odid`）照旧读得出；单据里有一张根不对 → `badCard`；换钥声明连不到卡的根 → `badCard`；`format: 3` → `tooNew`。**合并**：两张各加了一台设备的卡合并后两台都在；旧卡和带作废单的新卡合并，作废还在（防回放）；序号小的卡的名字不采用。
- `recovery`：编码再解码相同；每组改一个字符都能指出组号；大小写、空格、横线、`I/L/O` 的容错；长度不对。
- `seal`：§7.2 的 V1–V7 每条一个反例；第 1 版签名照旧 `Valid { direct }`；作废时间在签名之前 / 之后两种；成员证过期、没有 `publish`、单位作废了这张成员证；把成员证从签名块里拿掉（`as` 还是单位）→ 拒；把个人签名块里塞一张成员证、`as` 改成单位 → 签名原文变了，拒。
- `envelope`：§10.3。
- **样本**（第 0 步，§15）：用新代码生成一组第 2 版样本放进 `crates/formats/tests/data/`：`v2-card.odid`、`v2-card-rotated.odid`、`v2-pair.odpair`、`v2-signed-plugin.odplugin`、`v2-org-signed-plugin.odplugin`、`v2-student.odpack`、`v2-envelope.odenv`。以后冻结（R7）。

**主进程**（`crates/host/tests/`）：
- 建立身份：钥匙串里有三个账户，`me.odid` 验得过，`device.json` 对。
- 升级：造三个工作区，两个用同一把旧钥匙、一个用另一把 → 计划里两项；选第一把升级 → 根指纹等于它、卡里有一张换钥声明、三个 `<编号>/#identity` 都删了；中途让写钥匙串失败 → 什么都没删。
- 配对：两个临时数据目录当两台电脑；请求 → 核对码一致 → 同意 → 新电脑打开回执 → 两边的卡一致；核对码对不上 → `changedSinceInspect`；把回执给第三台电脑打开 → `notMine`。
- 恢复卡加入：不勾保管 → 钥匙串里没有 `#person/root`；勾 → 有。
- 作废：作废后被作废的那台电脑打开新卡 → `revoked: true`，签名 → `deviceRevoked`。
- 换钥：所有没作废的设备有新设备证；旧根签的插件新版（新根签）装上去走 `rotated`。
- `.publishers.json` 从第 1 版升上来：内容逐项对；前缀按规矩补。
- 规则表 §8.4 每条一个用例（沿用阶段 1 的十几个，加 `prefixOwner`、`rotated`、`acceptRoot`、`revokedDevice`、以单位名义签的官方前缀插件）。
- `onedesk-plugin sign`：用临时数据目录和内存钥匙保管处（测试钩子），签完 `onedesk-plugin check` 报 `valid`、`org` 对。

**内核**（`crates/kernel/tests/`）：
- 签章：设备签的章 `verified: valid`、`signedBy` 带设备名；用升级前的旧钥匙签的章升级后 `known: self`；改内容 → `invalid`。
- 资源包：阶段 1 的第 1 版样本（旧钥匙直接签）导入，再用升级后的设备签的第 2 版更新 → 成功（**这就是第十二章“做完”的第一条**）；`Rotated` 的出版者导入要确认；`Other` → `otherPublisher`。
- 来件、回件：设备签；收件人按根指纹。
- 通讯录：§7.4 的每种情况。
- 操作者：有身份时 `revisions.actor` 是 `user:<根>/<设备>`；没有身份时是 `user`。
- 迁移 0022 的升级测试（§5.3）。

**界面**（`e2e/identity.spec.ts`，新）：从“没有身份”开始：建立 → 恢复卡 → 核对两组 → 导出卡；升级的引导（用测试钩子造一个旧身份）；配对（两个工作进程、两个临时数据目录不好在一个窗口里做，这一条只测新电脑这半边：生成请求、显示核对码、打开回执）；设备表、作废确认框的文字。截图写到 `test-results/screenshots/`。

---

## 15. 分几步做

照 [stages/README](README.md) §1.3 设好 `CARGO_TARGET_DIR` 等环境变量。每步做完编译、跑对应测试，`pnpm check` 全过才提交。

| 步 | 做什么 | 做完查什么 |
|---|---|---|
| **0** | 依赖（§16.3）写进 `decisions.md`、加进 `Cargo.toml`；格式库 `pnpm lint` 允许的依赖名单跟着加 | `cargo build` 通过；`pnpm lint` 通过 |
| **1** | 格式库：`doc`、`identity`、`card` 第 2 版、`recovery`、`seal`、`envelope`；第 2 版样本 | §14 格式库的测试全过 |
| **2** | 主进程：身份文件夹、钥匙串账户、`app.identity*` 全部方法、升级、配对、恢复、作废、换钥、单位；工作进程的 `--identity` | §14 主进程的测试全过 |
| **3** | 内核：迁移 0022、`sealer()`、签章 / 资源包 / 来件 / 插件构建改用签名块；`signed_by` 按根；通讯录第 2 版；操作者 | §14 内核的测试全过；阶段 1 的全部测试照常通过 |
| **4** | 插件：`.publishers.json` 第 2 版、前缀、规则表、索引第 3 版、自动切换；`onedesk-plugin sign`；`pnpm plugin:pack` 签名 | 规则表的测试全过；`pnpm plugin:check-all` 通过 |
| **5** | 外壳：“我的身份”页、恢复卡、配对、设备表、单位、通讯录、签名说明、`actorLabel`；中文、日文文字；受保护的键 | `pnpm typecheck`、`pnpm test`、`e2e/identity.spec.ts` 通过 |
| **6** | 文档（§16.1）；整套 `pnpm check`；走查脚本没有退步；**从“新建”开始在真内核里走一遍**（原-19）：建身份 → 建一本书 → 签章 → 发布 → 在另一个工作区导入；程序书构建插件 → 安装试用 → 确认框写“你自己 · 本机名” | `pnpm check` 全过；走查报告没有新的失败 |
| **7** | 把这台开发机上已有的旧身份当真升级一次（开发版的数据目录），确认以前的签章、副本、插件都还认 | 截图记进本文件 §19 |
| **8**（等用户） | 用户建好官方单位（§18 第 5 件）以后：把它的卡放进 `crates/host/official.odid`，重新构建；用 `pnpm plugin:pack-all` 签全部官方外置插件 | `dist/plugins/` 里的包 `onedesk-plugin check` 都报以官方单位名义签 |

第 2、3、5 步都改协议，先跑 `pnpm gen:types`。第 5 步改外壳文字时，同一时间只有这一个会话改 `src/workbench/i18n/`。

---

## 16. 接口变更、文档和依赖

### 16.1 要跟着改的文档（同一次提交里改）

- `docs/book-spec/book-spec.md`：§12 身份卡改写（第 2 版、单据、合并、第 1 版只读）；新增“单据”“设备证”“作废单”“换钥声明”“成员证”“配对请求”“恢复码”“签名块”“加密信封”各一节；§9、§13、§15.4 的签名改成“`signature.json` 第 1 版或第 2 版”；§15.5 规则表换成 §8.4；§18 现状表加这几种格式；草案号升 0.4。
- `docs/plugins/spec.md` 和插件作者手册：签名块；以单位名义签；编号前缀属于出版者；`pnpm plugin:pack` 默认签名、`--unsigned`；`onedesk-plugin sign`；操作者的写法只供显示；`noIdentity` 改名 `noPerson`。
- `docs/manual/`：新增“我的身份”一节（建立、恢复卡、升级、配对、作废、换钥、单位）。
- 第一章原-13：例外名单加上“设置菜单里的页（我的身份、密钥、AI 设置）”（§0.9，用户 2026-11-28 同意）；`docs/plugins/spec.md` §0 同一条跟着改。
- 总设计各章（做完之后）：身-1 到身-28、核-12、插-16、插-19 改成〔已有〕；第六章 §5 的卡的草图改成“`devices` 直接放设备证”；身-27 补一句“落成外面包一层 `onedesk-sig/2`”；身-12 补 §0.5 的结论；第十二章阶段 2 的状态。

### 16.2 拟写进 `docs/decisions.md` 的条目

编号接着写进去时的最后一号往下取（现在最后是 D509；这里暂记 D-1 到 D-8）。

- **D-1** 身份三层（第六章，阶段 2）：人的根钥匙、设备的两把钥匙、设备证；人的身份存在 `<数据目录>/identity/`（只有主进程写），钥匙串账户 `#person/root`、`#device/sign`、`#device/box`、`#org/<指纹>/root`；工作区只记主人（迁移 0022 的 `owner` 表），`identity` 表留作升级前的身份、不再写；一个 macOS 用户账户一个人（§0.2）。修改 D153、D228（“没有应用级数据”的唯一例外，身-28）。
- **D-2** 单据的统一写法（R4 的单个文件）：`{signed, signature}`，签名盖 `<域名>\n<signed>`；设备证、作废单、换钥声明、成员证、配对请求的字段（§4.2–§4.7）；身份卡第 2 版是根钥匙签的一袋单据，合并取并集，序号只管名字（防回放）；第 1 版只读。恢复码：13 组 × 5 字符的 Crockford Base32，每组一个校验字，不加口令，不做二维码（§0.1）。
- **D-3** 签名块（身-7、身-27）：`signature.json` 第 2 版，设备签，带设备证、签名人最新的身份卡、可选的成员证和单位的卡；签名原文外面包一层 `onedesk-sig/2`（`as`、`at`、设备、成员证），内容的原文不变；第 1 版照旧能验（根直接签）；验法 V1–V7 一份，在格式库；作废之后才收到的、自称作废之前签的，有效但标明，插件不自动切换（§0.5）。签章的签名块存在 `stamps.seal`。
- **D-4** 现有身份升为根钥匙（身-10）：第一次启动时提示，可推迟；升级之前不能新签名（`notUpgraded`，§0.3）；几把旧钥匙时选一把，其余签换钥声明（`merged`）；读回核对后才删旧账户。
- **D-5** 配对走文件（§0.4）：`.odpair` 请求 + 身份卡作回执，核对码是设备编号的前 4 组；用恢复卡加入默认不留根钥匙。作废不可撤销；换钥时重签全部没作废的设备证，设备不用重新配对。
- **D-6** 别人怎么看待钥匙变了（身-14）：`Same` 自动合并；`Rotated` 确认一次（通讯录继承“已核对”；插件确认框勾选；资源包导入勾选）；`Other` 拒绝，插件可以“改认”（`acceptRoot`）。`.publishers.json` 第 2 版记根指纹、最新的卡、换过的根、前缀；从第 1 版直接升上来。编号前缀属于第一个签了名的出版者，随应用安装的插件的前缀属于官方发行身份；已经装着的照常加载。规则表新增 `prefixOwner`、`rotated`、`revokedDevice`、`notMember`、`memberExpired`。索引升到第 3 版。自动切换的“同一出版者”改成“根相同”。
- **D-7** 单位（§0.6）：单位的卡（`kind: org`）、成员证、以单位名义签（签名块带成员证）；这一阶段界面只有建单位、给自己发成员证、以单位名义签插件包；给别人发证、作废成员证拆到阶段 7 之前。官方发行身份是一个单位，卡在 `crates/host/official.odid`；`onedesk-plugin sign`；`pnpm plugin:pack` 默认签名（`--unsigned` 例外）。
- **D-8** 操作者（核-12）：`user:<根>/<设备>`，没有身份照旧 `user`；不改库结构；外壳按名字和设备名显示。加密给别人（身-25）只做出能力：HPKE 基本模式（X25519、HKDF-SHA256、ChaCha20-Poly1305），信封格式 §10.2；依赖见 §16.3。协议的全部改动见 §12。

### 16.3 新依赖（硬性规则 9）

| 包 | 用途 | 许可 | 替代方案和为什么不用 |
|---|---|---|---|
| `hpke`（0.12 或当时最新的稳定版，`default-features = false`，只开 `x25519` 和 `alloc`） | 加密给别人（§10）：RFC 9180 的标准做法 | MIT / Apache-2.0 | ① 自己用下面几个小库按 RFC 拼：可行，但等于自己再实现一遍标准，不如用现成的（身-25“不自己发明”）；② `hpke-rs`：许可是 MPL-2.0，不在允许范围；③ `age`：一整套文件加密工具，带口令加密等用不上的东西，太大；④ `crypto_box`（libsodium 的做法）：成熟，但不是 HPKE，第六章写明按 HPKE |
| `x25519-dalek` 2（经 `hpke` 带进来；内核也直接用它生成收信钥匙） | X25519 | BSD-3-Clause | 同一作者的 `ed25519-dalek` 已在用，`curve25519-dalek` 已经在依赖里 |
| `chacha20poly1305`、`hkdf`、`aead` 等（经 `hpke` 带进来） | 对称加密、钥匙派生 | MIT / Apache-2.0 | RustCrypto 的标准实现 |

- 开发时逐个核对 `Cargo.lock` 里新出现的每个包的许可都在 MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode-3.0 之内，列进 D-8；有一个不在，停下来告诉用户。
- 格式库的依赖名单（阶段 1 D504，`pnpm lint` 查）加上 `hpke`、`x25519-dalek`、`chacha20poly1305`、`hkdf`。
- 恢复码、身份卡、单据都**不需要**新依赖（Base32 自己写几十行，它不是加密）。

---

## 17. “做完”的验收清单

第十二章的三条，加上本设计的：

- [ ] **旧身份签的章、发的书在升级后照样验证通过**：升级前签的章 `valid`、`你签的`；升级前发的书，在别的工作区里被升级后新发的版本更新成功。
- [ ] **作废一台设备后它的新签名不被接受**：它签的插件包装不上（`revokedDevice`），它签的书导入不了，它自己不能再签。
- [ ] **换钥后订阅者不需要重新订阅**：换钥后新根签的书能更新旧副本（确认一次）；新根签的插件新版能装上（确认一次）。
- [ ] 升级：一把旧钥匙、几把旧钥匙两种都走通；指纹不变；旧账户删干净；中途失败不丢东西。
- [ ] 恢复卡：抄错一组能指出是哪一组；用恢复卡在另一个数据目录里加入成功。
- [ ] 配对：走文件成功；核对码对不上不签。
- [ ] 身份卡第 2 版：合并、防回放、第 1 版照旧能导入；阶段 1 的 OneDesk 打开第 2 版的卡说“请先更新”。
- [ ] 签名块：V1–V7；第 1 版签名照旧能验。
- [ ] 通讯录：换钥确认后继承“已核对”。
- [ ] 插件：`.publishers.json` 从第 1 版升上来不丢记录；前缀规则；规则表每一条；自动切换只在根相同时。
- [ ] 单位：建单位、给自己发成员证；以单位名义签的插件包，确认框写“OneDesk 签的（经办人：…）”。
- [ ] `pnpm plugin:pack` 默认签名；`--unsigned` 才不签。
- [ ] 历史和审计里的操作者显示“我 · 设备名”。
- [ ] 加密信封：RFC 测试向量对得上；三台设备都能打开，别的打不开。
- [ ] 迁移 0022 的升级测试通过。
- [ ] `pnpm check` 全过；走查没有退步；第 6 步从“新建”走了一遍。
- [ ] §16.1 的文档都改了；§16.2 的决定都写进 `decisions.md`；总设计里这些条文的状态改成〔已有〕。

---

## 18. “用过”：请你试的事

做完以后请你试这几件。**每一件要用的文件，开发会话会先做好，放在 `~/Desktop/OneDesk 阶段2试用/` 里**，文件名在下面每一件里写了。第 2、3 件要第二台电脑；没有的话，开发会话会在这台 Mac 上另做一个“第二台电脑”给你用：一个单独的 OneDesk 窗口，用另一个数据目录（文件夹里的 `打开第二台电脑.command`，双击就开），下面说的“另一台电脑”就是它。

开始之前：先把 OneDesk 更新到这一版，然后像平时一样打开。

### 第 1 件：把现有的身份升上来（约 3 分钟）

1. 打开 OneDesk，会弹出“你的身份要升级一下（两分钟）”。点**现在升级**。（如果当时点了“以后再说”：点右上角的**齿轮** → **我的身份** → 顶上横幅里的**开始**。）
2. 如果你有几个工作区、各自建过身份，会让你选一把：选你平时发书、发插件用的那个工作区里的那一把，点**下一步**。只有一把就没有这一步。
3. 看一眼名字和单位，点**下一步**。
4. 出现**你的恢复卡**：13 组，每组 5 个字符。**拿纸笔抄下来**。抄完点**我抄好了**。
5. 让你输入其中两组，照纸上的输进去，点**核对**。
6. 看到“升级好了”。**对的样子：** “我的身份”页上的**指纹和升级前一模一样**（升级前的指纹，开发会话会截图放在文件夹里 `升级前的指纹.png`，你对一下）；“我的设备”里有一行，是这台 Mac，状态写着“本机 · 保管根钥匙”。
7. 再看一眼以前的东西：打开一份以前签过章的文书，签章那里应该还是“你签的”；打开插件页，你以前用程序书装的插件，出版者还是“你自己”。

### 第 2 件：用恢复卡在另一台电脑上加入（约 3 分钟）

1. 在另一台电脑上打开 OneDesk → 右上角**齿轮** → **我的身份** → **这台电脑加入我已有的身份** → **用恢复卡**。
2. 照纸上的恢复卡，把 13 组输进去（大小写都行，可以不打横线）。故意输错一个字符试试：应该提示“第 N 组好像抄错了”。改对。
3. 出现一个指纹，问“是这个身份吗”。**对的样子：** 和第 1 件第 6 步的指纹一样。点**是**。
4. 问要不要打开身份卡：点**打开我的身份卡…**，选你在第 1 台电脑上导出的卡。（怎么导出：第 1 台电脑上 **我的身份** → **导出身份卡**，存到 `~/Desktop/OneDesk 阶段2试用/`。）
5. “这台电脑也保管根钥匙”**不要勾**，点**完成**。
6. **对的样子：** “我的设备”里有两行：第 1 台（保管根钥匙）、这一台（本机）。
7. 在这台电脑上，用程序书把 `~/Desktop/OneDesk 阶段2试用/小插件/` 构建一次、点**安装试用**。确认框应该写“出版者：你自己 · {这台电脑的名字}”。

### 第 3 件：配对，再作废一台（约 4 分钟）

1. 在**另一台电脑**上，先做一台“第三台”：开发会话在文件夹里放了 `打开第三台电脑.command`，双击。在它上面：**齿轮** → **我的身份** → **这台电脑加入我已有的身份** → **和我的另一台电脑配对**，名字填“试用三号”，存出 `试用三号.odpair` 到试用文件夹。记住屏幕上的**核对码**（4 组）。
2. 回到**第 1 台电脑**：**我的身份** → **我的设备** → **加入一台电脑…** → 选 `试用三号.odpair`。**对的样子：** 显示的核对码和“试用三号”屏幕上的一样。点**一样，同意**，把新卡存到试用文件夹。
3. 回到“试用三号”：点**打开另一台电脑给的身份卡…**，选刚存的卡。**对的样子：** “这台电脑已经加入 {你的名字} 的身份”。
4. 回到第 1 台电脑：**我的设备** → “试用三号”那一行的 **…** → **作废这台电脑…** → 选“现在” → 原因“不用了” → **作废**。把新卡导出到试用文件夹。
5. 在“试用三号”上：**打开另一台电脑给的身份卡…**，选刚导出的卡。**对的样子：** 顶上出现“这台电脑已经作废”。再在它上面用程序书构建插件，应该说它不能再签名。
6. 开发会话事先在“试用三号”作废之前让它签了一个插件包 `试用三号签的.odplugin`，又在作废之后签了一个 `作废后签的.odplugin`。回到第 1 台电脑，按 **⌘⇧P** 打开命令面板，输入“安装插件”，选**安装插件…**，分别装这两个：第一个装得上、确认框写“签名的那台电脑后来作废了”；第二个装不上，写“签这个包的那台电脑已经作废”。

### 第 4 件：换一次根钥匙（约 3 分钟）

> 换钥是真的会换掉你的身份的指纹，所以这一件**用开发会话准备的试用身份做**，不动你自己的：双击文件夹里的 `打开试用身份.command`，开一个带着试用身份“试用人”的 OneDesk。

1. 在“试用人”的窗口里：**我的身份** → **更多** → **换一把根钥匙…** → 原因选“怀疑泄露” → **继续**。
2. 出现新的恢复卡，抄下（随便抄在纸上），核对两组。
3. **对的样子：** 指纹变了；下面“换过的钥匙”里有旧指纹；“我的设备”里的设备都还在，不用重新配对。
4. 回到**你自己的** OneDesk：点右上角**齿轮** → **导入文件…**，选文件夹里的 `试用人的书-换钥后.odpack`（你之前已经导入过 `试用人的书-换钥前.odpack`，开发会话会先替你导入好）。**对的样子：** 导入框里写“出版者 试用人 换了钥匙，有旧钥匙签的证明”，要勾“我知道了”才能导入；导入后副本更新到新的一版，没有要你重新订阅。

### 第 5 件：建官方单位，签官方插件（约 5 分钟，请在你自己常用的这台 Mac 上做）

1. **我的身份** → **我掌印的单位** → **新建单位…** → 名字填 **OneDesk** → **建立**。
2. 出现单位的恢复卡：**手抄两份**（§0.7），核对两组。
3. **对的样子：** “我掌印的单位”里有一行“OneDesk”，旁边写“你是成员：发行、签章、收发文”。
4. 点这一行 → **导出单位的身份卡**，存到试用文件夹，文件名 `official.odid`。
5. 告诉开发会话“官方单位建好了”。开发会话会把这张卡放进 OneDesk、重新构建，再用你的电脑把官方插件全部签一遍（第一次会弹出“onedesk-plugin 想使用钥匙串”，请点**始终允许**）。

### 第 6 件：装一遍签了名的官方插件（约 5 分钟，等第 5 件之后开发会话准备好）

1. 更新到开发会话新构建的 OneDesk。
2. 按 **⌘⇧P** 打开命令面板，输入“安装插件”，选**安装插件…**，从 `dist/plugins/` 里任选三个官方插件（开发会话会把路径写在试用文件夹的 `说明.txt` 里）。
3. **对的样子：** 确认框写“出版者：OneDesk（经办人：{你的名字}）”；你以前装着的没签名的旧版本，这次写“这个插件以前的版本没有签名。从这一版起只认这个出版者”。
4. 再装文件夹里的 `冒牌官方插件.odplugin`（开发会话用一个别的身份签的、编号以 `org.onedesk.` 开头）。**对的样子：** 装不上，写“org.onedesk.* 这一组编号属于 OneDesk”。

记下任何看不懂的话、不对的地方。清零之后这一阶段才算“用过”。

---

## 19. 和第一章逐条的对照

| 条文 | 这一阶段怎么守 |
|---|---|
| 原-1、原-2 | 不加任何具体功能。身份、签名、加密都不认识任何插件 |
| 原-3 到原-11（书） | 不碰书和角色。签章、发布、重印、来件的逻辑都留在原来的插件和内核模块里，只换了“签名”这一步 |
| 原-8（先问现实） | 三层照身份证、私章、授权书、挂失、换证、公章、工作证（§1.1）。恢复卡照“复印件锁在保险柜里”；配对照“去办授权书要本人到场核对”；改名字只在保管设备上，照“改证要去办证的地方”；作废不能撤销，照挂失 |
| 原-11（容器保持简单） | 工作区变简单了：不再有钥匙，只记主人。身份卡也简单：一袋单据，合并就是取并集 |
| 原-12 到原-17（产品要求） | 不涉及新的资源类型和页面类型。“我的身份”页现在就不选环境（`identity-page.tsx:14` 的 `usesEnv: false`），这一阶段照旧。原-13 的例外名单里没有它，见 §0.9。每件事只有一个入口（原-16）：配对只在“我的设备”，恢复卡只在“我”那一块 |
| 原-18（不乱加东西） | 总设计之外加的都在 §0 请你定：恢复码的写法、一台电脑一个人、升级的时机、配对走文件、作废后收到的东西更严、单位做到哪、官方身份的保管、依赖。“改认出版者”是身-14 第三行写明要有的手动确认。没有别的新功能 |
| 原-19（从“新建”走一遍） | 第 6 步（§15）从“新建”建书、签章、发布、导入，程序书从新建构建、试用 |
| 原-20、原-21（内核要小） | 单据、身份卡、签名块、恢复码、信封全在格式库，内核只多一个 `sealer()` 和读身份文件夹；配对、升级、换钥这些“管身份”的事在主进程。内核里没有密码学代码以外的新东西 |
| 原-22（核心和模块） | 格式库是底层库；身份是核心的一部分（每种设备都要签名），加密信封以后给“对账”“信件”两个模块用 |
| 原-23（一条写入管线） | 工作区里的写入（主人、签章、通讯录、副本）都走管线；身份文件夹和 `.publishers.json` 一样，是主进程管的应用级文件，不是工作区的数据（身-28 明写的唯一例外） |
| 原-24（密钥只在钥匙串） | 根钥匙、设备钥匙、单位钥匙只在钥匙串（§5.2）；身份文件夹、身份卡、签名块里只有公钥；恢复码只在屏幕上和你的纸上，“存成文本文件”会提醒删掉 |
| 原-25（策略只能加严） | 别人的放宽都要本机确认：换钥要确认一次，没有声明的换人要手动改认；作废后才收到的东西比总设计更严（§0.5） |
| 原-26（离开本机的加密） | 做出加密的能力（§10）；真用上在阶段 5、6 |
| 原-27（来路要验明） | 所有签名一个验法（§7.2）；作废、换钥的消息跟着每个签名块走；编号前缀归出版者，防冒用官方编号 |
| 原-28（服务器） | 不涉及。一切经文件做；身份登记处是阶段 8 |
| 原-29（先设计后开发） | 本文件；确认之前不写代码 |
| 原-30（做完先用过） | §18 |
| 硬性规则 1 | 主进程、内核、格式库不出现插件名；官方前缀从内置清单算，不写死 |
| 硬性规则 2 | 插件的工作方式不变；插件看不到私钥，读到的操作者只是一串显示用的文字 |
| 硬性规则 3 | 只用现有基础组件，不写新样式 |
| 硬性规则 4 | 新文字在 `src/workbench/i18n/` 和语言插件；内核、主进程只给 reason |
| 硬性规则 5 | 不涉及 |
| 硬性规则 6 | 只新增迁移 0022，带升级测试 |
| 硬性规则 7 | 同原-24 |
| 硬性规则 8 | 测试只用内存库、临时目录、内存钥匙保管处；`onedesk-plugin sign` 的测试走测试钩子，不碰默认数据目录和系统钥匙串 |
| 硬性规则 9 | §16.3 |
| 硬性规则 10 | 协议、文件格式、命令行的变更都列在 §12、§16.2，写进 `decisions.md` |
