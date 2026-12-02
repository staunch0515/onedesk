# 网页版的主机：架设和管理

给架设和管理 OneDesk 网页版主机的人（单位的运维）。用 OneDesk 的人不用看这一章。设计见 `docs/blueprint/14-web.md` 和 `docs/blueprint/stages/4-5-web.md`，所有决定见 `docs/decisions.md` 的 D555 到 D558、D561。

## 它是什么

网页版是单位自己的一台 Linux 主机，跑一个程序 `onedesk-server`。大家用浏览器打开它的网址，每个人看到的是自己的 OneDesk：自己的工作区、自己的插件、自己的钥匙文件。主机上每人一个目录，每人一套工作进程；Linux 上每个工作进程被关在这个人的目录里（Landlock），读不到别人的东西。

登录不用口令：每个人的浏览器是他的一台设备，第一次由他的电脑批准（或者他在浏览器里输入恢复卡），以后浏览器用自己的设备钥匙签名登录。主机查这个人在不在门禁名单里，再查他的最新名片（从身份登记处取）上有没有这个浏览器、有没有被作废。

**管理员能看到什么**：主机上每个人的工作区（它们就在主机的硬盘上）。管理员**看不到**：每个人的密钥（在钥匙文件里加密，打开它要这个人浏览器里的开锁码）。管理员也不能替谁登录、替谁签名。登录页上写着“这台主机由谁管理”。

**主机替人签名**：一个人愿意的话，可以在“我的身份 → 这台主机替你签名”里让自己的电脑批准这台主机，主机就成了他的一台设备，钥匙放在他的钥匙文件里。只有他登录着时主机才签名；他在电脑上随时可以单独作废它（D561）。建身份、恢复卡、换钥匙、作废设备这些要用根钥匙的事，主机上一律不做。

## 需要什么

- 一台 Linux 主机（x86_64 或 arm64），内核 5.13 以上（Landlock）；Ubuntu 22.04、Debian 12 都可以。
- 一个网址和 HTTPS 证书。通常由反向代理（Caddy 或 nginx）做 HTTPS，`onedesk-server` 只听本机。
- 能连到身份登记处（`registry`），以及插件要连的外部系统。
- 一个专门的系统账号（下面写作 `onedesk`），不用 root 跑。

## 文件

```
/opt/onedesk/
  onedesk-server        主机程序
  onedesk-worker        工作进程（每人每个工作区一个）
  plugins/              随应用安装的插件
  web/                  外壳（构建好的网页：workbench.html、assets/）
/srv/onedesk/           主机的数据目录（--data），只给 onedesk 账号（0700）
  server.json           配置
  access.json           门禁名单
  audit.jsonl           审计（只追加）
  admin.sock            管理员命令用的套接字（程序运行时才有）
  people/<身份号码>/     每人一个目录
    workspaces/…        这个人的工作区
    secrets.odkeys      钥匙文件（加密）
    secrets.keys.json   打开钥匙文件的几份包装（每个浏览器一份、口令一份）
    files/              这个人的“文件”文件夹：插件唯一能用的文件夹；上传下载也在这里
    files/.deleted/     “删到废纸篓”放在这里
    .tmp/               临时文件
```

## 安装包

一个压缩包装着全部东西：`onedesk-server-<版本>-linux-<架构>.tar.gz`（架构是 `x86_64` 或 `aarch64`，和服务器 `uname -m` 一致），旁边有它的 `.sha256`。里面：

```
onedesk-server  onedesk-worker  onedesk-registry   三个程序
web/  plugins/                                     外壳网页、随应用的插件
install.sh                                         安装和升级
deploy/                                            systemd 服务、Caddy 和 nginx 样例（地址待填）
MANUAL.md                                          这一章
VERSION                                            版本、架构、编译时的 glibc、提交号
```

程序要求服务器的 glibc 不比 `VERSION` 里写的旧（Debian 12 上打的包能装 Debian 12、Ubuntu 24.04 及更新的系统；要装 Ubuntu 22.04 就在 Debian 11 上打）。

**打包**（开发的人做，在一台 Linux 上，装好 Rust、Node 22、pnpm，仓库里先 `pnpm install`）：

```bash
scripts/build-server-linux.sh
```

结果在 `dist/server/`。在 Mac 上可以直接交叉编译出 x86_64 的包（用 zig 当编译器，按 glibc 2.31 编，Debian 11、Ubuntu 20.04 及以后都能装；要先 `brew install zig` 和 `rustup target add x86_64-unknown-linux-gnu`）：

```bash
scripts/build-server-linux.sh --cross x86_64
```

交叉编出来的程序在 Mac 上跑不了，第一次要在服务器上（或同架构的 Linux 容器里）装一遍试过再交出去。也可以进 Linux 容器打本机架构的包（OrbStack 或 Docker Desktop，见 `docs/handoff/linux-trial.md` 的 `od-linux`）：

```bash
docker exec -u dev -w /src od-linux scripts/build-server-linux.sh
```

```bash
docker cp od-linux:/src/dist/server/. dist/server/
```

## 第一次架设

总共四步：拷包、跑安装脚本、配反向代理、让人进来。网址用主域名前面加 `desk.`，比如主域名是 `example.com` 就是 `desk.example.com`；它要和 jabiz 在同一个主域名下（通行密钥才能用），并且定下以后告诉 jabiz，加进它的 `passkeys.origins`。

1. 把安装包拷到服务器上，核对、解开：

   ```bash
   sha256sum -c onedesk-server-1.1.0-linux-x86_64.tar.gz.sha256
   ```

   ```bash
   tar xzf onedesk-server-1.1.0-linux-x86_64.tar.gz && cd onedesk-server-1.1.0-linux-x86_64
   ```

2. 跑安装脚本（只有这一行要填：网址、名字、谁管理、身份登记处）：

   ```bash
   sudo ./install.sh --address desk.example.com --name "某某单位的 OneDesk" --admin "信息部 张三" --registry https://registry.example.com
   ```

   它做这些事：建系统账号 `onedesk`（不能登录）；程序装到 `/opt/onedesk`（root 的，只读）；建数据目录 `/srv/onedesk`（0700，只有 `onedesk` 能进）并写 `server.json`；装好 systemd 服务 `onedesk` 并启动，等它答应了才算完；在 `/opt/onedesk/examples/` 写好填了网址的反向代理样例。

   | 选项 | 意思 |
   |---|---|
   | `--address` | 大家在浏览器里打开的网址（不带 `https://`）。第一次必填 |
   | `--admin` | 谁管理这台主机，登录页上会写出来。第一次必填 |
   | `--name` | 登录页上的主机名字。缺省 `OneDesk` |
   | `--registry` | 身份登记处的网址。`here`：登记处也装在这台机器上（见下面“登记处装在同一台”） |
   | `--listen` | `onedesk-server` 听哪里，缺省 `127.0.0.1:8470` |
   | `--prefix`、`--data` | 程序和数据放哪，缺省 `/opt/onedesk`、`/srv/onedesk` |
   | `--no-start` | 只装不启动 |
   | `--no-systemd` | 不装服务（没有 systemd 的机器会自动这样），脚本最后告诉你怎么手动启动 |

   `server.json` 只在第一次写；以后再跑脚本不动它，要改就直接编辑它（各项见下面“设置”），再 `sudo systemctl restart onedesk`。

3. 反向代理。HTTPS 由它做，`onedesk-server` 只听本机。

   - **Caddy**（会自己申请和续期证书）：把 `/opt/onedesk/examples/Caddyfile` 里那一段加进 `/etc/caddy/Caddyfile`，`sudo systemctl reload caddy`。
   - **nginx**：把 `/opt/onedesk/examples/nginx-onedesk.conf` 拷到 `/etc/nginx/sites-available/onedesk`、链到 `sites-enabled/`，把两行 `ssl_certificate` 改成这个网址能用的证书（主域名的通配符证书 `*.example.com` 也行），然后：

     ```bash
     sudo nginx -t && sudo systemctl reload nginx
     ```

   样例里已经有 WebSocket（`/ws`）的转发、一小时的长连接、100 MB 的上传上限和 `X-Forwarded-For`。如果反向代理不在这台机器上，把它的地址加进 `server.json` 的 `trustedProxies`，`listen` 改成这台机器对代理开放的地址并配 `tls`（或者在两台之间走内网 + 防火墙只放行代理）。

4. 检查：

   ```bash
   curl -s https://desk.example.com/healthz
   ```

   回 `{"ok":true}` 就通了。浏览器打开 `https://desk.example.com` 应该看到“登录到 某某单位的 OneDesk”和“由 信息部 张三 管理”。

5. 让第一个人进来（身份号码在那个人电脑上 OneDesk 的“我的身份”里）：

   ```bash
   sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin add ABCD-2345 张老师 --data /srv/onedesk
   ```

   主机上没有“管理员账号”这回事：能以 `onedesk` 账号执行命令（也就是有这台机器 sudo 权限）的人就是管理员；`--admin` 只是写给大家看的名字。管理员自己要用网页版，也是一样用 `admin add` 加自己的号码。

### 装好以后的整体检查（开发的人做）

在开发的 Mac 上（仓库里，`onedesk-devhost` 编好），对装好的主机跑一遍“两个人同时登录、各进各的、移出名单的进不来”。它会在登记处建两个测试身份，测完把他们移出名单：

```bash
ONEDESK_INSTALLED_URL=https://desk.example.com ONEDESK_INSTALLED_ADMIT='ssh 服务器 sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin {op} {number} --data /srv/onedesk' pnpm exec playwright test e2e/server-installed.spec.ts
```

登记处不在 `https://desk.example.com/registry` 时加 `ONEDESK_INSTALLED_REGISTRY=…`；代理用的是自签证书（只在试装时）加 `ONEDESK_INSTALLED_INSECURE=1`。截图在 `test-results/screenshots/installed-*.png`。

### 登记处装在同一台

身份登记处（`onedesk-registry`）是大家的电脑和这台主机查名片的地方，必须是同一个。单位还没有登记处时，可以装在这台机器上：

```bash
sudo ./install.sh --address desk.example.com --admin "信息部 张三" --registry here
```

它多装一个服务 `onedesk-registry`（只听本机 `127.0.0.1:47830`，数据在 `/srv/onedesk-registry`）；反向代理样例里的 `/registry/` 那一段把 `https://desk.example.com/registry` 转给它。大家的电脑要用这个登记处：现在还没有界面上的设置，要在 Mac 的终端里执行一次，再重新打开 OneDesk：

```bash
launchctl setenv ONEDESK_REGISTRY https://desk.example.com/registry
```

### 没有 systemd 的机器

（容器里常见。）`install.sh` 会跳过服务，最后打出启动命令：

```bash
sudo runuser -u onedesk -- sh -c 'umask 077; exec /opt/onedesk/onedesk-server serve --data /srv/onedesk' &
```

机器重启后要重新执行。能用 systemd 就用 systemd。

### 升级

拷新的安装包、解开，在里面执行（不带选项）：

```bash
sudo ./install.sh
```

它停掉服务、换掉 `/opt/onedesk`（旧的留在 `/opt/onedesk.previous`，到下次升级才删）、再启动。`server.json` 和所有人的数据不动；大家的浏览器要重新连一下（不用重新批准）。退回上一版：

```bash
sudo systemctl stop onedesk && sudo mv /opt/onedesk /opt/onedesk.bad && sudo mv /opt/onedesk.previous /opt/onedesk && sudo systemctl start onedesk
```

### 卸载

```bash
sudo systemctl disable --now onedesk
```

然后删掉 `/etc/systemd/system/onedesk.service`、`/opt/onedesk`。`/srv/onedesk` 是所有人的数据，确定不要了再删。

### 设置（`/srv/onedesk/server.json`）

```json
{
  "name": "某某单位的 OneDesk",
  "admin": "信息部 张三",
  "origin": "https://desk.example.com",
  "listen": "127.0.0.1:8470",
  "trustedProxies": ["127.0.0.1", "::1"],
  "idleMinutes": 30,
  "allowProcess": false,
  "allowFolders": false,
  "isolation": "landlock",
  "registry": "https://registry.example.com",
  "web": "",
  "plugins": "",
  "worker": "",
  "maxUploadMb": 100
}
```

| 项 | 意思 |
|---|---|
| `origin` | 大家在浏览器里打开的网址，必须和实际一致（登录签名里带着它，WebSocket 查它） |
| `listen` | 听哪里。`127.0.0.1:端口`、`[::1]:端口` 或 `unix:/run/onedesk/onedesk.sock`。别的地址必须配 `tls`，否则不启动 |
| `trustedProxies` | 反向代理的地址；只信它们送来的 `X-Forwarded-For`（最后一跳）。走 unix 套接字时对面一定是代理 |
| `tls` | 不用反向代理、自己做 HTTPS 时：`{ "cert": "/path/fullchain.pem", "key": "/path/key.pem" }` |
| `idleMinutes` | 一个人多久不用就停掉他的工作进程（内存里的库钥一起清掉） |
| `allowProcess` | 插件能不能在主机上运行程序。缺省不能 |
| `allowFolders` | 插件能不能用“文件”以外的文件夹。缺省不能 |
| `isolation` | `landlock`（缺省）：每个工作进程关在自己人的目录里；系统不支持时程序拒绝启动。`none` 只用于试验 |
| `registry` | 身份登记处的网址 |
| `web`、`plugins`、`worker` | 外壳、插件、工作进程在哪。空着就是程序旁边的 `web/`、`plugins/`、`onedesk-worker`（安装脚本就是这样装的） |
| `maxUploadMb` | 一次上传最多多大（反向代理的上限要不小于它） |

### 不用安装脚本时

手动做的话，就是脚本做的那几件事：

```bash
sudo useradd --system --user-group --home-dir /srv/onedesk --no-create-home --shell /usr/sbin/nologin onedesk
```

```bash
sudo install -d -o onedesk -g onedesk -m 0700 /srv/onedesk
```

```bash
sudo runuser -u onedesk -- /opt/onedesk/onedesk-server init --data /srv/onedesk --origin https://desk.example.com --name "某某单位的 OneDesk" --admin "信息部 张三" --registry https://registry.example.com
```

再把安装包 `deploy/onedesk.service` 里的 `@PREFIX@`、`@DATA@` 换成 `/opt/onedesk`、`/srv/onedesk`，放到 `/etc/systemd/system/onedesk.service`：

```bash
sudo systemctl daemon-reload && sudo systemctl enable --now onedesk
```

## 第一次登录（告诉用的人）

1. 在浏览器里打开网址，输入自己的身份号码，点“让我的电脑批准”。
2. 在自己电脑的 OneDesk 里会出现这个浏览器的请求，核对两边的核对码一样，点“同意”。
3. 浏览器自己进去。以后打开网址直接进。

没有电脑的人点“用我的恢复卡”，在浏览器里输入恢复卡。恢复卡只在浏览器里用，不发给主机。

同一个人换一个新浏览器时：钥匙文件只认以前打开过它的浏览器。建议每个人第一次登录后在“我的身份 → 这个浏览器”里设一个钥匙文件的口令，新浏览器用口令打开。都没有时，登录页可以“重新开一个钥匙文件”（主机上存的密钥要重新填，工作区不受影响）。

清掉浏览器里这个网站的数据，就等于丢了这台设备，要重新批准。Safari 要把网站加到程序坞或主屏幕，否则可能自己清掉。

## 管理员命令

都以 `onedesk` 账号、带 `--data /srv/onedesk` 运行，例如 `sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin online --data /srv/onedesk`：

| 命令 | 做什么 |
|---|---|
| `admin add <号码> [备注]` | 让这个人进来 |
| `admin remove <号码>` | 不再让他进来；正在用的立刻停掉。他的目录留着 |
| `admin list` | 门禁名单 |
| `admin online` | 谁在线、几个浏览器、闲了多久、开着哪些工作区 |
| `admin health` | 程序在不在、几个人在线 |
| `admin stop <号码>` | 停掉这个人的工作进程（他要重新登录） |
| `admin backup <号码> <目标目录>` | 拷一份这个人的目录（钥匙文件照样是加密的）。他在线时拒绝，先 `stop` |
| `admin restore <号码> <来源目录>` | 把备份放回去；原来的目录改名留在旁边 |

每一条都记进 `audit.jsonl`（谁、做了什么、对谁，不记内容）。登录、登出、拒绝、作废浏览器、重新开钥匙文件也记在这里。

## 备份和恢复

`/srv/onedesk` 就是全部数据（用了 `--registry here` 的话还有 `/srv/onedesk-registry`）。钥匙文件拷走了也打不开：要这个人浏览器里的开锁码或他设的口令。

**整台备份**（最稳，要停一两分钟；可以放进每晚的定时任务）：

```bash
sudo systemctl stop onedesk
```

```bash
sudo tar -C /srv -czpf /var/backups/onedesk-$(date +%F).tar.gz onedesk
```

```bash
sudo systemctl start onedesk
```

`tar` 说 `admin.sock: socket ignored` 不用管（那是程序运行时的套接字）。备份文件里有所有人的工作区（钥匙文件是加密的），只给 root 看：`sudo chmod 600 /var/backups/onedesk-*.tar.gz`，再拷到别的机器上。

**整台恢复**（比如换了一台机器，或者要退回某一天）：

```bash
sudo systemctl stop onedesk
```

```bash
sudo mv /srv/onedesk /srv/onedesk.before-restore
```

```bash
sudo tar -C /srv -xzpf /var/backups/onedesk-2026-12-03.tar.gz
```

```bash
sudo systemctl start onedesk
```

新机器上先照“第一次架设”装好程序（`install.sh`），再做上面四步；`onedesk` 账号的编号在两台机器上可能不同，恢复后执行一次 `sudo chown -R onedesk:onedesk /srv/onedesk`。网址变了就改 `server.json` 的 `origin`（大家的浏览器要重新登录，不用重新批准）。确认恢复的没问题后再删 `/srv/onedesk.before-restore`。

**一个人的备份和恢复**（不停服务，别人照常用）：

```bash
sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin stop ABCD-2345 --data /srv/onedesk
```

```bash
sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin backup ABCD-2345 /srv/onedesk-backups/ABCD-2345-2026-12-03 --data /srv/onedesk
```

目标目录必须还不存在，而且 `onedesk` 账号能写（比如先 `sudo install -d -o onedesk -g onedesk -m 0700 /srv/onedesk-backups`）。他在线时拒绝，所以先 `stop`。放回去：

```bash
sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin restore ABCD-2345 /srv/onedesk-backups/ABCD-2345-2026-12-03 --data /srv/onedesk
```

它先停掉这个人、把他现在的目录改名留在旁边（`people/ABCD2345.before-restore-<时间>`），再放回备份。他下次登录看到的就是备份时的样子。

## 安全上要知道的

- 不要用 root 跑；不要把 `isolation` 设成 `none`。
- `allowProcess` 打开后，插件能在主机上运行程序（仍然关在这个人的目录里，但能用 CPU、网络）。只在信得过所有人的主机上开。
- 一个人的浏览器被他在电脑上作废后，最多一分钟主机就踢掉它的会话、删掉它那份钥匙包装。
- 每个人一分钟内最多试 30 次登录（按地址）。

## HTTP 接口（给写反向代理规则、做监控的人）

| 路径 | 说明 |
|---|---|
| `GET /healthz` | `{"ok":true}`，不要登录 |
| `GET /api/login/info` | 主机名字、管理员、网址 |
| `POST /api/login/pair`、`/admitted`、`/challenge`、`/answer`、`/card`、`/recovered` | 登录（浏览器自己调用） |
| `GET /api/session`、`POST /api/logout`、`POST /api/session/passphrase` | 会话 |
| `GET /api/files/download?path=`、`POST /api/files/upload?name=` | 这个人的“文件”文件夹 |
| `GET /ws` | WebSocket，外壳和工作进程之间的协议 |
| 其余 | 外壳的网页（`web` 目录） |
