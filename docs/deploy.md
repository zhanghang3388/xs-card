# XS 数字商城部署与恢复

## 本机备份

Windows 开发环境在项目根目录运行以下命令。脚本固定使用项目数据库端口 55439 和 `.local/objects`，仅导出 `public` 模式。每次恢复都创建独立数据库和目录，保留当前运行库。

```powershell
$folder = & .\scripts\backup.ps1
& .\scripts\restore-test.ps1 -Folder $folder
```

备份目录含 `store.dump`、`objects.tar` 和 `checks.json`。恢复脚本校验两个文件的 SHA-256，恢复到独立库后列出核心记录数。演练副本含私有数据，核验后应清理。只恢复可信备份。密钥 `.local/store.key` 和支付密钥需要单独加密保管。启用对象存储时另行备份存储桶。

## Linux 与 Docker Compose

当前工作区已验证 Windows 原生运行和本地恢复。容器配置已做 YAML 解析与 Shell 语法检查，仍需在有 Docker 的服务器上构建和验收。使用独立服务器或空白数据卷，避免带入演示订单。域名解析至主机，开放 80 与 443，3080 仅绑定回环地址。确认子网 `172.30.94.0/24` 没有冲突，修改时同步更新 `XS_PROXY_IP` 和 edge 静态地址。

在项目根目录新建权限为 600 的 `.env`。以下命令使用两个独立的随机口令，不覆盖已有文件。先将域名换成自己的域名。

```sh
umask 077
if [ ! -e .env ]; then
  printf 'XS_DOMAIN=%s\nXS_DB_PASSWORD=%s\nXS_PG_ADMIN_PASSWORD=%s\n' shop.example.com "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" > .env
fi
docker compose config --quiet
docker compose up -d --build
docker compose ps
```

`XS_DOMAIN` 只填域名，省略协议和路径。应用使用非超级用户 `xs_store`。数据库初始化脚本只在空数据卷运行，后续修改 `.env` 不能直接更改已有数据库口令。`store` 容器关闭模拟支付，初始库无商品。Caddy 负责 HTTPS 并阻断公网后台路径。Caddy 覆盖客户端 IP 请求头，应用只信任指定代理。使用上游 CDN 时需另外核对可信代理与实际买家 IP，避免多人共用一个计数器。

在受信任的终端用 SSH 转发服务器的回环端口 `ssh -L 3080:127.0.0.1:3080 user@server`。浏览器打开 [本机后台](http://127.0.0.1:3080/admin)，如本机演示服务占用 3080，请先停止该服务。仅在自己的安全终端读取容器内的 `/app/.local/admin-initial.txt`，首次登录后修改密码并启用两步验证。正式购买、查询和支付回调使用配置的 HTTPS 域名。

可在运行环境注入 README 中列出的 SMTP 与 S3 变量。易支付密钥放在 `private` 卷的 `/app/.local/` 下，确保 UID 10001 可读。启动后立即将 `store.key` 单独安全备份，丢失将无法解密已有数据。不要公开配置输出和私有目录。上线前核对真实支付回调、签名、邮件送达与文件下载，并确认公网访问 `/admin` 被拒绝。

## 自动备份和隔离恢复

`backup` 容器在商城表初始化完成后运行一次，此后间隔 24 小时。备份包含数据库和本地文件对象，保存在主机 `backups/<UTC时间戳>/`。定期查看日志与磁盘使用量，配置异地加密备份与保留期。当前脚本保留历史副本，不自动删除。备份不包含 `.env`、`private` 卷或外部 S3 桶。

```sh
docker compose run --rm backup once
docker compose logs --tail 20 backup
# 把时间戳替换成上一步输出的备份名
docker compose run --rm --entrypoint sh backup /opt/restore.sh 20261217T090000Z
```

恢复操作新建 `xs_restore_...` 数据库和 `backups/xs_restore_.../` 目录，运行中的商城不切换。仅使用可信的本机备份。正式切换前，先暂停写入，核对备份时间点后的新增交易，确保新库、对象目录和密钥匹配，核验订单与原版文件。切换应在维护窗口完成，并保留旧库以便回退。
