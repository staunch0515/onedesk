# 放正本的主机：装、配对、开机自己起来

给要用“正本制”的书（几个人交上去、一台机器统一入账的账簿、出入库单这类）的人。只是几个人对等合写一本书的，不用主机。设计见 `docs/blueprint/stages/7-shared-books.md` 第 9 节和附件乙第 8–9 节，决定见 `docs/decisions.md` 的 D734–D737、D842。

## 它是什么

主机是你的（或你们单位的）**一台设备**，和你的另一台电脑一样有自己的设备钥匙和设备证，只是没有窗口，一直开着。它是同一个程序 `onedesk-server` 的一种用法（网页版是另一种）。它在自己的文件夹里有一个工作区：放正本，把成员交上来的件按书里的规矩入账，再把结果写回共用箱。

**它能看到书的内容**：主机是保管人的一台设备，有书钥。管主机的人能看到这本书，和单位的档案室一样。交给别人保管的共用箱（坚果云的共享文件夹）照旧看不到内容。

## 需要什么

- 一台一直开着的 Mac（或 Linux 机器）。
- 你自己的 OneDesk 已经有身份，并且用一个**同步箱**（比如坚果云里的一个文件夹）同步。主机就是通过这个同步箱加入的，和加一台新电脑一样。
- 书的共用箱如果是共享文件夹，主机这台机器上也要能看到那个文件夹。

## 第一次：配对

在主机上打开终端（下面的文件夹换成你的）：

```bash
onedesk-server host init --data ~/OneDeskHost --name "办公室的主机" --box-kind org.onedesk.box.folder:box --box-folder "/Users/me/Nutstore/OneDesk 同步箱" --folder "/Users/me/Nutstore/手册共用箱"
```

- `--box-kind`、`--box-folder`：你自己的同步箱是哪种、在哪个文件夹。
- `--folder`：书的共用箱所在的文件夹（几本书就写几个 `--folder`）。
- `--unlock`：主机的钥匙文件的口令从哪里来。Mac 上默认 `keychain`（钥匙串里放一个随机的钥匙，主机启动时自己取）；Linux 上可以用 `systemd-creds`（systemd 的加密凭据）或 `prompt`（每次启动时手输口令）。

它会说“已经通过同步箱提出请求”，并显示一个**核对码**。回到你自己的电脑：

1. 点一下“立即同步”。
2. **设置 → 身份** 里会出现“有一台新电脑要登录：办公室的主机”。
3. 核对屏幕上的核对码和主机终端上的一样，点 **同意**。

主机终端上接着显示“已同意，正在从同步箱取工作区……”，最后显示 `"joined": true`。完成后，你“我的设备”里多了一台“办公室的主机”。

## 运行

```bash
onedesk-server host serve --data ~/OneDeskHost
```

显示 `READY` 就是起来了。它会定时和你的同步箱、每本书的共用箱各做一轮：取成员交上来的件、入账、把结果写回去。

### 开机自己起来

```bash
onedesk-server host install --data ~/OneDeskHost
```

- Mac：写一个 launchd 的用户服务（`~/Library/LaunchAgents/org.onedesk.host.plist`），登录以后自己起来，出错了自己重启。
- Linux：写一个 systemd 的用户服务（`~/.config/systemd/user/onedesk-host.service`）。

不要了：`onedesk-server host uninstall --data ~/OneDeskHost`。

### 看状态

```bash
onedesk-server host status --data ~/OneDeskHost
```

显示这台主机是谁的、同步箱最后一次同步是什么时候、每本共用的书：共用箱、最后一轮、有多少件等着入账、入了多少件。`host now` 先马上做一轮再显示。

## 钥匙在哪里

- 设备钥匙在主机文件夹里的钥匙文件 `host/secrets.odkeys` 里，加了密，格式和网页版一样。
- 打开它的东西不在文件夹里：Mac 上在钥匙串（服务名 `onedesk-host`），Linux 上在 systemd 的加密凭据里，或者在你脑子里（`prompt`）。
- 主机的文件夹里找不到设备私钥、书钥的明文。

## 主机坏了

1. 在另一台机器上重新 `host init`（换一个名字，比如“办公室的主机 2”）。
2. 在书的经管人员页上把“正本在”换成新主机，点“生效”。
3. 在“我的设备”里作废旧主机。

新主机从共用箱的快照和流水恢复正本，从旧主机最后入账的那一号接着记；还没入账的件新主机接着处理。旧主机作废以后写的，谁也不收。

## 还没有的

- **主机自己听网络**（成员不经共享文件夹、直接连主机交件，设计第 9.3 节）和配套的存放插件“主机”还没做。现在主机和成员之间都经共享文件夹（设计推荐的用法）。
- Linux 上的这一遍（`systemd-creds`）这一阶段没有在 Linux 上跑过。
