# 规范的样本

这里是公开规范（`../book-spec.md`）里提到的样本文件的副本，给不用 OneDesk 的程序核对用。原本在
`crates/formats/tests/data/`，由测试写一次，以后不再重新生成（规则 R7）；两处内容相同。

## 证明记录（§26，阶段 7）

| 文件 | 是什么 |
|---|---|
| `proof-volume.odproof` | 一卷五件的整卷证明，证明人是 `proof-witness.odid` 的人（`sig`） |
| `proof-letter.odproof` | 其中 `v1-letter.odletter` 的单件证明 |
| `proof-renewed.odproof` | 上面那份的续证（多一层 `earlier`） |
| `proof-v7-before.odproof`、`proof-v7-after.odproof` | `proof-v7-letter.odletter` 的证明：证明时间在签名设备作废之前、之后（作废单在 `proof-v7-card.odid` 里） |
| `proof-journal.json` | 一页账页摘要（原件，`what: journal`） |
| `v1-letter.odletter`、`v1-reply.odletter`、`v2-student.odpack` | 卷里的另外三份原件（阶段 1、2 的样本） |
| `proof-bad-witness.odproof` | `proof-letter.odproof` 多了两个查不过的证明人：一个把 `at` 改早了（签名对不上）、一个第 1 版的签名块（字符串，当作签名查不过）。只丢这两个，证明照样成立（D643 ⑦⑥） |
| `proof-revoked-later.odproof`、`proof-revoked-before.odproof` | 同一个证明人在它的设备作废之前、之后签的两份单件证明（没有 `path`）；作废单在 `proof-witness-revoked.odid` 里，按读者存着这张卡来查：之前签的照算并标“后来作废了”，之后签的不算（D643 ⑧） |
| `proof-witness-expected.json` | 上面三份该查出的树根、证明时间、每个证明人算不算和原因 |
| `proof-expected.json` | 每份证明该查出的树根、证明时间（毫秒）、V7 是否该标“后来作废” |
| `proof-ahead-letter.odletter`、`proof-ahead-card.odid` | 一封信，和签它的设备的作废单：作废单写的日子比它真正写下的时候晚（D804） |
| `proof-ahead-revocation.json`、`proof-ahead-revocation.odproof` | 这张作废单签的文字（原件 `revocation`）和它的证明，证明时间早于信的证明 |
| `proof-ahead-letter.odproof` | 信的证明。只带它：不标“后来作废了”；连作废单的证明一起带：照常标（答案在 `verify-expected.json` 的 `with`） |

把任何一份原件改一个字节，它的证明就应该查不过（`proofMismatch`）。

## 包之间的引用（§9.2、§9.3.1）

没有签名的两个资源包，只写一次。

| 文件 | 是什么 |
|---|---|
| `refs-a.odpack` | 被引的书《Units 单位》：Seconds、Minutes、Hours 三页 |
| `refs-b.odpack` | 引它的书《Clock 钟表》：一页里的 `[[…]]` 指向《Units 单位》的三页、一本两个包里都没有的书（《Calendar 日历》）里的 Days，和它自己的 Hands；带 `links` 和描述包外目标的 `targets`。它里面也有一页叫 Days（同名的，不是它指的那页）。Hours 的编号是《Units 单位》另一个印次的，这个包里的 Hours 换了编号 |
| `refs-expected.json` | 在一个空的工作区里先导入 b、再导入 a、再打开“按名称找”、再关上，每一步每处引用该指向哪里（`null` 是等着），导入 b 前该列出哪些接不上，等着的该带什么著录 |

核对程序只读、只查 `targets` 的格式（§9.2），不去接；接是导入的一方的事（§9.3.1）。

## 换锁（§28）

用演习算法 `test-dup`（以 `test-` 开头，永远不是正式的算法）写的，只写一次。

| 文件 | 是什么 |
|---|---|
| `rot-card.odid` | 带 `rootKeys`（`test-dup`）和 `also` 的身份卡 |
| `rot-letter-both.odletter` | 第一步：新旧两种都签的来件 |
| `rot-letter-new.odletter` | 第二步：只签新锁的来件 |
| `rot-letter-stripped.odletter` | 第一步的来件，`also` 被撕掉 |
| `rot-expected.json` | 每份在“只认第一代”和“认 `test-dup`”时各该是什么；§28.3 的派生向量 |
| `rot-algorithms.json` | 一份演习用的现状表（§28.4），样本自己的出版者签的：签名有效，四项如写 |
| `rot-proof-renewed.odproof` | `proof-letter.odproof` 用演习摘要 `test-sha256` 续的一层（§26.2、§26.3 的整树续，D803）：只认第一代的读成 `tooNew`，认演习的有效、两层、时间仍是里层的 |
| `rot-org-card.odid`、`rot-org-early.odletter`、`rot-org-forged.odletter`、`rot-org-full.odletter` | 单位的新锁（D805）：带新根钥匙的单位的卡，和以单位名义签的三封信——成员证在单位拿到新锁以前签发、以后签发没带 `also`（伪造的样子，认演习的拒绝）、以后签发带了 `also` |

## 混合加密（§32）

新锁 `xwing-hkdf-sha256-chacha20poly1305`（X-Wing），只写一次（2026-12-11）。一个人两台电脑：“Old Mac”只有第一代的收信钥匙，“New Mac”另有 X-Wing 的（`boxKeys`）。两台的收信私钥是**公开的样本钥匙**（`hy-keys.json`），只用于打开这些样本。

| 文件 | 是什么 |
|---|---|
| `hy-keys.json` | 两台样本设备的收信私钥（第一代和 X-Wing），公开的 |
| `hy-card.odid` | New Mac 的设备证带 `boxKeys` 的身份卡：8-0 以前的读者照旧有效（新键忽略） |
| `hy-mixed.odenv` | 给两台：Old Mac 一项第一代、New Mac 一项新锁。外面是第一代，旧读者的 Old Mac 照旧打得开 |
| `hy-new.odenv` | 全是新锁：旧读者说 `tooNew`（`alg`） |
| `hy-letter.odletter` | 新锁封的来件，里面是 New Mac 签的来件 |
| `hy-keyfile.odenv` | 同步箱的钥匙文件（Old Mac 发给 New Mac，新锁；单元 `hy-unit`、书钥号 2） |
| `hy-later-box.json` | New Mac 请保管电脑写进新锁钥匙的 `onedesk-later-box/1`，对照 `hy-card.odid` 有效 |
| `hy-bad-enc.odenv`、`hy-bad-swap.odenv`、`hy-bad-twice.odenv`、`hy-bad-suite.odenv` | 改过的：New Mac 那项 `enc` 改一个字节；两项的设备对调；两项都写成 Old Mac；那项的 `suite` 写成 `test-kem`。打开分别是“不是给你的”“不是给你的”、`schema`、`tooNew` |
| `hy-expected.json` | 每份用样本钥匙打开的结果（`after80`）和 8-0 以前的读者的结果（`before80`） |
| `hy-vector.json` | §32.1 的测试向量（固定种子、固定封装随机数、固定内容钥匙） |
| `hy-browser-card.odid` | 另一个人：一台电脑 “Mac”（带 X-Wing）和一个网页版的浏览器 “Chrome · macOS”，浏览器的设备证写 `receives: false`（D920，§32.3）：不给它加密、不算 `weak`。2026-12-17 写一次 |

## 同步箱（§21，盘点单 §21.12）

`box/`，只写一次（2026-12-17）。一个人、一台设备的一个同步箱 `box/sample/`；`box/card.odid` 是这个人的卡，`box/keys.json` 是这台设备公开的样本收信私钥，`box/expected.json` 是照 §21.10 读出来该是什么。三张盘点单里只有最旧的完整（中间那张缺书的结账，最新那张书的结账哈希不对），所以该装最旧的。工作区单元的 `seen` 带 `want`（§21.5）。`ckpt/` 里名字带 ` (1)` 的是网盘的冲突副本，不看（§21.1）。
