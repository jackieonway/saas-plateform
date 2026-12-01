# 部署

导航：[数据库与运行配置](#全新数据库)｜[已有 Nginx 部署](#使用已有宿主机-nginx-部署)｜[升级、回退与版本保留](#升级回退与版本保留)

平台、身份服务、客户门户、通知服务和业务 API 分别构建、配置及发布。使用各自目录作为 Docker build context；不从相邻仓库复制运行时代码。镜像使用经批准的不可变摘要，密钥与私有配置存放在源码外。

## 全新数据库

先执行[全新安装](fresh-installation.md)。平台/身份共库，门店、工单和客户门户独立建库。每个库只使用当前 `0001` 基线；不采用旧迁移历史，也不将旧数据自动导入新库。

平台 canonical migration job 完成结构和显式 bootstrap，随后按[角色交接](../ops/identity-deployment/README.md)建立 migration、identity、platform、bridge owner 和独立 runtime 权限。身份与平台 runtime 不执行 DDL、seed 或权限授予。

初始化结构不等于登记账号、RP、服务客户端、业务应用和授权。首次部署应明确提供管理员、固定 issuer、精确 RP callback、外部密钥及各用途的独立凭据，再验证 readiness。

## 运行配置

平台只支持 SSO/BFF，必需配置见[SSO](sso-only.md)。`IDENTITY_REMOTE_ENABLED=true` 的平台关闭内嵌 provider，通过校验证书的 HTTPS 调用独立身份服务。认证失败或上游不可用不回退。

`compose.yml` 用于独立 edge 网关，`compose.host-nginx.yml` 用于已有宿主 Nginx。复制相应 `compose*.env.example` 到受保护的配置路径，填写镜像摘要、数据库、issuer/RP/CA/keyring、网关来源、网络和独立指标密钥。示例不能直接作为生产凭据。

已有 Nginx 的来源、CSP、宿主资源、微应用代理、OIDC 与通知路由见[网关说明](#使用已有宿主机-nginx-部署)。认证主机、平台主机和客户门户的 callback/私有 API 边界不能混用。

通知服务使用受限数据库角色和平台明确 authority，业务服务使用自己的 APP_RESOURCE 私有服务凭据和准确允许来源。PostgreSQL TLS 与 HTTP TLS 分别配置，不能据 HTTPS 推断数据库连接已强制校验证书。

## 发布与恢复

先验证数据库/角色/issuer readiness，再验证平台 → SSO → 回调 → 成员选择、客户 RP 隔离、撤销、503、应用授权和通知。成功编译、fixture 或旧报告不能替代该部署的验收。

应用版本的切换、回滚与保留见[版本保留](#升级回退与版本保留)；备份与恢复见[运维](README.md#运维工具)。恢复只接受当前 schema 和同一逻辑数据库集合，恢复后重置会话/凭据并重新核验，不用历史 UUID 搬迁工具。

## 私有资源服务入口

资源后端的 `PLATFORM_API_ORIGIN` 必须指向显式配置的私有 HTTPS listener，同时路由其准确 `POST /api/apps/{code}/authorize` 与 `/internal/platform/apps/{code}/*` 目录合同。通知服务的 `PLATFORM_API_BASE_URL` 同样使用能提供 `/api/internal/notifications/context-proof` 的私有入口。它们不是浏览器的公开平台 origin；公开网关拒绝这些服务端口。

可以使用同一证书主机名加独立私有端口，但端口、监听地址、网络允许范围、精确方法／路径、CA 挂载及每个服务的来源配置都必须由部署责任人核实。任务 fixture 的 `https://console.saas.test:24444` 只说明一种隔离验证布置，不代表现有生产入口。缺少实际私有 listener 或 CA 时列为发布候选／正式切换前置，不将变量指向公开 443 作为替代。

## 使用已有宿主机 Nginx 部署

适用于 Linux 宿主机运行 Nginx、同机 Docker 运行平台和业务服务。已有 Nginx 提供公开 HTTPS，容器只向 `127.0.0.1` 发布端口，平台使用 `compose.host-nginx.yml`。

### 1. 平台容器

将 [compose.host-nginx.env.example](../compose.host-nginx.env.example) 复制到源码外私有文件，例如 `/srv/saas/private/platform.env`，填写镜像摘要、数据库、管理员、签名凭据、指标凭据、公开来源。先创建或核对受控网络：

```sh
docker network create --driver bridge --subnet 172.30.0.0/24 platform-edge
docker network inspect platform-edge --format '{{(index .IPAM.Config 0).Gateway}}'
```

`HOST_NGINX_PROXY_IP` 填 API 实际收到的 Nginx 连接对端 IP，通常为 Docker bridge 网关，需按环境实测。它用于可信代理检查，不能填写访客地址或整个网段。

在平台 `backend` 执行：

```sh
docker compose --env-file /srv/saas/private/platform.env -f compose.host-nginx.yml config --quiet
docker compose --env-file /srv/saas/private/platform.env -f compose.host-nginx.yml up -d
docker compose --env-file /srv/saas/private/platform.env -f compose.host-nginx.yml ps
```

不与 `compose.yml` 合并，否则其 gateway 也会启动。默认回环端口如下；业务由各自仓库部署：

| 服务 | 宿主机地址 | 容器端口 |
| --- | --- | --- |
| 平台静态服务 | `127.0.0.1:18080` | `8080` |
| 平台 API | `127.0.0.1:13001` | `3001` |
| 工单 API / 静态服务 | `127.0.0.1:3004` / `127.0.0.1:3013` | `3004` / `8080` |
| 门店 API / 静态服务 | `127.0.0.1:3031` / `127.0.0.1:3014` | `3031` / `8080` |
| 可选通知 | `127.0.0.1:13003` | `3003` |

这些回环地址供宿主机 Nginx 使用。平台 API 容器内的 `127.0.0.1` 指 API 容器，不能直接作为业务静态代理上游；生产登记经真实 HTTPS 网关可访问的地址，并配置允许来源。

### 2. 配置 HTTPS 与微应用路径

使用[完整宿主 Nginx 示例](examples/host-nginx.conf.example)，放到 `http` 级包含目录，例如 `/etc/nginx/conf.d/saas.conf`。完整文件包含 `map` 和 `upstream`，不能整体放入已有 `server` 块。替换域名、证书链与私钥，避免同一域名存在重复生效站点。只启用已部署服务，其余 location 保持 404。

| 路径 | 规则 |
| --- | --- |
| `/auth`、`/api` | 保留原路径转到平台 API；`/auth` 归 BFF Cookie owner |
| `/micro-proxy/` | 保留完整路径和查询到平台 API，禁止升级连接 |
| `/work-orders-api`、`/stores-api` | 保留前缀到独立业务 API |
| `/sub-apps/<code>/versions/<version>/` | 精确版本路由，剥离版本前缀到对应静态服务 |
| `/micro/<code>` | 宿主 SPA 导航 |

`/micro-proxy/` 必须被平台后端接管，不能落入宿主静态 fallback。代理只提供已登记的静态内容，业务 API 和 WebSocket 使用各自路由。配置见[环境 URL](environment-url-entries.md)和[静态代理](environment-url-entries.md#url-微应用静态代理)。

当前 qiankun 使用 HTML 脚本求值，最终宿主 CSP 的 `script-src` 需要允许 `'unsafe-eval'`。完整示例已为宿主 location 设置该策略并隐藏上游 CSP，渲染器的宿主默认值与之相同。检查面板或其他代理是否额外添加更严格的 CSP。只登记管理员批准的可信 HTML/UMD；求值许可不代表可以加载任意来源，资源连接仍使用准确白名单，不放宽为通配符。显式 `trustedHtmlEval: false` 会阻止 qiankun，只有不运行微应用时才使用。

固定版本前缀须匹配前端 `APP_VERSION` 和平台注册版本。历史版本要保留独立旧静态服务或不可变版本树，不能全部指向一个滚动更新容器。缺失文件返回 404。

### 3. 检查并加载

```sh
sudo nginx -t
sudo systemctl reload nginx
```

先检查成功，再 reload。真实域名验收证书、登录、刷新、OAuth、API、qiankun 加载/卸载、业务操作、JS/CSS MIME、最终 CSP、缺资源 404 和后端审计来源 IP。

### 4. 可选通知

按 [compose.notification.env.example](../compose.notification.env.example) 准备私有配置和数据库身份，在 `backend` 执行：

```sh
docker compose --env-file /srv/saas/private/platform.env --env-file /srv/saas/private/notification.env -f compose.host-nginx.yml -f compose.notification.yml -f compose.host-nginx.notification.yml --profile notification config --quiet
docker compose --env-file /srv/saas/private/platform.env --env-file /srv/saas/private/notification.env -f compose.host-nginx.yml -f compose.notification.yml -f compose.host-nginx.notification.yml --profile notification up -d
```

私有 CA 按已有 overlay 配置信任。`/socket.io/` 转给回环通知端口，保留升级头和读取期限。来源、身份和授权仍由通知服务检查。

### 5. 认证中心和标准客户端

认证中心使用独立 HTTPS 域名、固定 issuer 和自己的 `/oauth/*`；公开网关拒绝其 `/internal/*`。平台域名的旧 `/oauth`、`/oidc`、`/api/oauth`、`/api/oidc`、演练、设备授权及旧 consent 路径固定 404，不能改为转发或 SPA fallback。

第三方接入使用[独立 OIDC RP 与机器 CLI](../../../saas-examples/oidc-rp/README.md)，在其自己的 HTTPS 来源登记准确 callback。平台网关不代理该 RP 的 Cookie、callback 或客户端凭据。

### 6. 已有 Nginx 也在容器内时

容器 Nginx 的回环地址指其自身。应加入受控 edge 网络，改用 `backend:3001`、`frontend-web:8080` 和业务 DNS，重新核对可信代理 IP、证书、CSP 和路由。渲染策略和临时 HTTPS 检查见[网关说明](../nginx/README.md)。

私有 `POST /api/apps/{code}/authorize` 由独立 APP_RESOURCE 服务调用，公开网关固定返回 404；浏览器 `/api/apps/session-token` 和应用 context 继续转发。业务 API 的 `PLATFORM_API_ORIGIN` 与通知服务的 `PLATFORM_API_BASE_URL` 必须使用另行配置的私有 HTTPS listener，且证书主机名、CA 和精确路径可达性经过核对。当前公开网关模板不创建该私有 listener；配置缺口属于发布前置，不能改用公开 origin 绕过隔离。

## 升级、回退与版本保留

平台程序升级、微应用入口切换、静态资源清理和数据库恢复是四类操作。qiankun 统一浏览器运行方式，环境 URL 与固定版本仍各自有交付和保留规则。

### 平台升级

升级前记录当前前后端镜像摘要、私有配置、数据库迁移历史、环境 URL、发布 active/previous 指针和网关路由，验证备份可从远端取回。在隔离环境检查新 API 与当前 schema、宿主和业务 SDK 的兼容性，通过后按[平台部署](deployment.md)更新镜像。

新增迁移通过新文件执行，不重写已应用 SQL 或 checksum。平台启动迁移不是数据库回退工具。旧 API 镜像可能拒绝较新的迁移历史，即使旧查询能读取部分表，也不能推断可以直接回退。需要数据库恢复时使用新的隔离目标，见[恢复指南](../ops/recovery/README.md)。

宿主静态镜像更新也需保留已打开页面的旧 chunk。registry 中保留旧镜像，不等于旧资源 URL 仍在线；实际网关和静态存储必须继续提供它们。

### 微应用入口变更

| 当前入口 | 变更或回退步骤 |
| --- | --- |
| 环境 URL | 保存原地址及代理状态，在对应环境修改 URL，核对新 revision、实际 browserEntryUrl 和资源；恢复时重设原地址 |
| 发布 active 指针 | 登记新不可变版本，执行服务端预检，通过后激活；回滚接口会重新预检 previous 版本 |

环境 URL 优先于该环境发布指针。因此已配置直接 URL 时，仅回滚发布指针可能不会改变用户实际加载入口。切回版本发布前，要明确移除对应环境 URL 配置并验收。环境 URL 是可变配置，不具备旧 revision 的长期资源保留承诺，见[环境 URL](environment-url-entries.md)。

每次变更检查最终 CSP、qiankun 加载/卸载、组织切换、撤权、业务读写、MIME 与缺资源 404。HTML 预检通过不能代替实际浏览器生命周期和业务授权验收。

### 静态产物与清理围栏

固定版本路径 `/sub-apps/<app>/versions/<version>/` 一经发布，应持续对应同一份产物。保留 HTML 及其全部静态依赖，不能只留入口，不能把所有历史前缀指到新容器。

清理失败或远端结果未知时围栏继续有效，查询和处理原任务。原清理任务重试可以排队，但不会提前把产物改回可部署。外部维护不得删未知路由、容器或目录来掩盖所有权冲突。

### 只读保留预览

`GET /api/applications/{id}/releases/retention-preview` 需要具备相应权限的平台根管理上下文。[管理 CLI](../tools/platform-admin/README.md) 对应命令：

```sh
saas-platform-admin retention-preview --app-code work-orders --minimum-age-days 30 --keep-latest 5
```

`minimumAgeDays` 为 30–3650，`keepLatest` 为 5–1000。默认保留 30 天或最近 5 版，两种保护取并集；还保护 active、previous、跨环境引用、共享 URL/摘要、未来时间、外部所有权和在途操作。环境参数不能作为可安全删除的隔离边界。

结果固定声明 `applyAvailable:false`、`deletionPermitted:false`。此预览没有 apply/delete 能力，候选项仅供进一步人工核对，不能当成删除授权。

### 在途操作与恢复材料

发布操作具有持久保护。结果未知、取消或依赖失败时不能靠 TTL 自动解除；应核对原意图、任务和审计，正常结束只释放自身保护。

审计、通知、业务软删除、会话、幂等 receipt 和提醒 intent 有不同保留约束，不套用静态版本的天数。备份应保存数据库实际引用的全部 URL 版本、SDK 和网关路由；现有 pilot 恢复工具只验证固定材料布局及已收集文件摘要，不能自动证明数据库引用或 HTML 依赖齐全。在线保留不能代替恢复演练和可测量的 RPO/RTO。
