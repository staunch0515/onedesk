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

## 第一次架设

1. 建账号和目录：

   ```bash
   sudo useradd --system --home /srv/onedesk --shell /usr/sbin/nologin onedesk
   ```

   ```bash
   sudo install -d -o onedesk -g onedesk -m 0700 /srv/onedesk
   ```

2. 写配置（以 `onedesk` 账号）：

   ```bash
   sudo -u onedesk /opt/onedesk/onedesk-server init --data /srv/onedesk --origin https://desk.example.com --name "某某单位的 OneDesk" --admin "信息部 张三"
   ```

   然后编辑 `/srv/onedesk/server.json`，至少填上 `registry`、`web`、`plugins`、`worker`：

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
     "web": "/opt/onedesk/web",
     "plugins": "/opt/onedesk/plugins",
     "worker": "/opt/onedesk/onedesk-worker",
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
   | `maxUploadMb` | 一次上传最多多大 |

3. 让人进来（身份号码在那个人电脑上的“我的身份”里）：

   ```bash
   sudo -u onedesk /opt/onedesk/onedesk-server admin add ABCD-2345 张老师 --data /srv/onedesk
   ```

4. 用 systemd 跑。`/etc/systemd/system/onedesk.service`：

   ```ini
   [Unit]
   Description=OneDesk web host
   After=network-online.target

   [Service]
   User=onedesk
   Group=onedesk
   UMask=0077
   ExecStart=/opt/onedesk/onedesk-server serve --data /srv/onedesk
   Restart=on-failure
   NoNewPrivileges=true
   ProtectSystem=strict
   ReadWritePaths=/srv/onedesk
   PrivateTmp=true

   [Install]
   WantedBy=multi-user.target
   ```

   ```bash
   sudo systemctl enable --now onedesk
   ```

5. 反向代理。Caddy（自动申请证书）：

   ```
   desk.example.com {
     reverse_proxy 127.0.0.1:8470
   }
   ```

   nginx：

   ```nginx
   server {
     listen 443 ssl http2;
     server_name desk.example.com;
     ssl_certificate     /etc/letsencrypt/live/desk.example.com/fullchain.pem;
     ssl_certificate_key /etc/letsencrypt/live/desk.example.com/privkey.pem;
     client_max_body_size 100m;
     location / {
       proxy_pass http://127.0.0.1:8470;
       proxy_http_version 1.1;
       proxy_set_header Upgrade $http_upgrade;
       proxy_set_header Connection "upgrade";
       proxy_set_header Host $host;
       proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
       proxy_read_timeout 1h;
     }
   }
   ```

6. 检查：`curl -s https://desk.example.com/healthz` 回 `{"ok":true}`。

## 第一次登录（告诉用的人）

1. 在浏览器里打开网址，输入自己的身份号码，点“让我的电脑批准”。
2. 在自己电脑的 OneDesk 里会出现这个浏览器的请求，核对两边的核对码一样，点“同意”。
3. 浏览器自己进去。以后打开网址直接进。

没有电脑的人点“用我的恢复卡”，在浏览器里输入恢复卡。恢复卡只在浏览器里用，不发给主机。

同一个人换一个新浏览器时：钥匙文件只认以前打开过它的浏览器。建议每个人第一次登录后在“我的身份 → 这个浏览器”里设一个钥匙文件的口令，新浏览器用口令打开。都没有时，登录页可以“重新开一个钥匙文件”（主机上存的密钥要重新填，工作区不受影响）。

清掉浏览器里这个网站的数据，就等于丢了这台设备，要重新批准。Safari 要把网站加到程序坞或主屏幕，否则可能自己清掉。

## 管理员命令

都以 `onedesk` 账号、带 `--data /srv/onedesk` 运行：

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

## 备份

- 整个 `/srv/onedesk` 就是全部数据。停掉服务后整个拷走最稳；不停服务时用 `admin backup` 一个人一个人地拷。
- 钥匙文件拷走了也打不开：要这个人浏览器里的开锁码或他设的口令。
- 搬到另一台主机：拷目录，改 `server.json` 的 `origin`（大家的浏览器要重新登录，不用重新批准）。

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
