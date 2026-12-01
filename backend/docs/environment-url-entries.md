# 环境 URL 入口

环境 URL 入口让平台在某个环境加载一个可变地址的 qiankun HTML 微应用，适合独立部署和开发联调。它与固定版本 release 共存：URL 记录优先于该环境 active release，移除 URL 记录后恢复按 release 或应用默认入口解析。

实现位于 `src/application_entries.rs`，解析函数由 `migrations/0001_init.sql` 定义；静态资源代理位于 `src/micro_proxy.rs`。代理行为见[微应用 URL 代理](#url-微应用静态代理)。

## 支持条件与选择顺序

独立微应用必须是 `entryType=HTML`、`runtimeMode=TRUSTED`，且 `basePath` 为 `/micro/{appCode}`。内建平台路由不通过这个入口加载。现行启用应用的数据库约束要求 HTML + TRUSTED；旧 iframe/ESM 数据只用于历史迁移和明确重新配置，不是可选择的加载方案。

平台使用自己的 `APPLICATION_ENVIRONMENT` 解析有效入口，不接受普通页面请求临时指定环境。当前选择为：

1. 该环境存在 URL entry：使用该记录，代理开关决定返回原始地址还是代理地址。
2. 没有 URL entry 且有 active release：使用该 release 的入口、版本和 ID。
3. 没有以上记录：使用应用默认入口；内建平台路由始终返回空微应用入口。
4. 独立微应用元数据不符合 HTML + TRUSTED：有效入口返回空，不回退旧加载器。

SQL 返回的 source 名称可能为 `URL`、`RELEASE`、`LEGACY`；其中 LEGACY 表示应用表默认入口来源，不表示 iframe 运行模式。当前行为以 `0001_init.sql` 中的函数定义和源码为准。

## 管理 API

```http
GET /api/applications/<application-id>/url-entry?environment=development
PUT /api/applications/<application-id>/url-entry?environment=development
DELETE /api/applications/<application-id>/url-entry?environment=development
Authorization: Bearer <platform-session-access-token>
```

三种操作都要求 `system:application` 和平台租户根组织上下文。PUT/DELETE 在数据库锁等待后检查真实会话及当前管理权限。environment 为 1–32 位小写字母、数字、下划线或中划线，首字符必须为字母或数字。

PUT 只接受：

```json
{
  "entryUrl": "http://localhost:5174/",
  "proxyEnabled": true
}
```

`proxyEnabled` 可省略，默认 true。示例 origin 必须先由运维加入当前环境的 `MICRO_ALLOWED_ORIGINS`；不是任意可提交的上游地址。GET 在没有记录时返回 JSON null；DELETE 成功返回 null。保存后返回：

```json
{
  "applicationId": "018f0000-0000-7000-8000-000000000001",
  "environment": "development",
  "entryUrl": "http://localhost:5174/",
  "proxyEnabled": true,
  "revision": "018f0000-0000-7000-8000-000000000002",
  "updatedAt": "2026-10-23T12:00:00Z",
  "browserEntryUrl": "/micro-proxy/work-orders/018f0000-0000-7000-8000-000000000002/"
}
```

每次实际改变地址或代理开关会生成新 revision；完全相同的保存保持 revision 和时间不变。该接口没有 expectedVersion 参数，不能把 revision 当成 PUT 的乐观锁。

## URL 校验

地址必须是最终 HTML 文件（.html/.htm，忽略大小写）或以 / 结尾的目录，必须是完整 HTTP(S) URL。服务端校验：

- origin 在 `MICRO_ALLOWED_ORIGINS` 精确 allowlist 中；production 环境要求 HTTPS。
- 禁止用户名、密码、fragment、反斜线、控制字符，序列化后最多 2000 字符。
- query 参数名称不允许 `token`、`access_token`、`session`、`session_token`、`client_secret`，以及平台保留的 `__platform_entry`、`__saas_execution`、`__saas_lease`，检查不区分大小写。
- 平台托管的 `/sub-apps/{app}/versions/...` 固定版本目录不能用作可变 URL entry，应使用 release 激活和回滚。

保存 URL 配置不等于完成 release 预检，不会生成版本制品、不可变 release 或生产发布证明。入口服务仍需提供可被 qiankun 加载的 HTML、生命周期及正确资源路径。

## 浏览器代理入口

开启代理时，browserEntryUrl 为 `/micro-proxy/{appCode}/{revision}/`，上游 query 会保留。代理只根据当前环境已登记、已启用且符合 qiankun 元数据的记录选上游；URL 中不能指定其他 host。revision 变化后旧地址不继续解析当前配置。

代理是匿名静态资源通道，不转发平台或业务身份，不承担业务 API、cookie 或 WebSocket 代理。关闭代理时浏览器直接访问 entryUrl，微应用部署需要自行满足跨域资源加载和网络访问条件。无论采用哪种方式，应用身份都通过 SDK 3.0.0 和应用专用令牌传递，不能塞进 URL。

有效应用上下文的 `application.entryUrl` 是浏览器可用入口。URL entry 对应 `deploymentVersion=null`、`entryVersionId=revision`；固定 release 则返回相应版本和 release ID。入口 revision 用于识别配置变化，不证明上游内容不可变。

## 与发布、回滚和审计的关系

激活或回滚 release 时会在指针事务内清除同一环境的 URL override，避免新指针被旧可变入口遮蔽。若清理或审计失败，入口与发布指针一起回滚。仅删除 override 不删除 release 历史或原制品。

配置变更动作 `CONFIGURE_APPLICATION_URL_ENTRY` 使用事务审计，保存前后只记录应用/环境、代理开关、revision 和是否已配置，不把带查询参数的上游地址写入审计。读写权限详见[管理审计](management-audit.md)。

## 联调与排查

开发联调时先启动微应用 HTML 服务，登记其精确 origin，再用管理界面或 API 保存当前环境 URL。打开平台 `/micro/{appCode}`，从应用上下文确认 entryUrl 和 entryVersionId，再检查 HTML、JS、CSS 的实际响应与 qiankun 生命周期。

出现空入口时检查应用状态、HTML/TRUSTED 元数据、basePath 和当前 APPLICATION_ENVIRONMENT；出现旧页面时核对 revision、环境以及 URL override 是否仍优先；代理 404 时核对记录是否删除、revision 是否过期、应用是否停用。生产启用失败应检查 HTTPS 与 allowlist，而不是放宽为任意 origin。

回归位于 `src/release_tests/url_entries.rs`：环境与 revision、一致上下文、审计失败回滚、激活/回滚清除 override、qiankun HTML 上传及锁等待后的权限撤销。`src/micro_proxy/tests.rs` 覆盖代理边界。数据库测试需要隔离 PostgreSQL 环境，见[开发文档](development.md)。

## URL 微应用静态代理

直接 URL 入口启用 `proxyEnabled` 后，平台通过 `/micro-proxy/{code}/{revision}/` 提供 HTML 与静态资源。业务导航仍是 `/micro/{code}/*`。revision 来自环境 URL 配置；重新保存改变配置会换 UUID，旧 revision 返回 404，避免旧应用加载新上游资源。

### 路径映射

假设登记 `https://orders.example.com/client/index.html?locale=zh`：

| 浏览器资源 URL | 上游请求 |
| --- | --- |
| `/micro-proxy/orders/{revision}/?locale=zh` | `/client/index.html?locale=zh` |
| `/micro-proxy/orders/{revision}/assets/main.js?v=2` | `/client/assets/main.js?v=2` |
| `/micro-proxy/orders/{revision}/orders/123` | `/client/orders/123`，仍按静态类型/MIME约束 |

入口也可使用以 `/` 结尾的上游目录。代理将缺少末尾斜杠的 revision 地址规范化；入口应直接指向最终 HTML 或目录。重定向必须留在登记入口的同源目录内。

代理只负责传输，不全局改写 HTML、CSS 或 JavaScript 的地址：

- qiankun 可以按 HTML 入口解析 script、stylesheet，子应用仍要正确设置 publicPath。
- 挂载后的图片相对路径、内联样式、CSS字体及动态 chunk 可能按宿主业务地址解析，应使用正确构建 URL、运行时 publicPath 或内联资源。
- `/assets/main.js` 指向宿主根，不能自动映射上游 `/client/assets/main.js`。
- Webpack 可采用 qiankun 注入的 `__INJECTED_PUBLIC_PATH_BY_QIANKUN__`；现有 Vite UMD 示例主要使用单包及内联资源。
- 业务路由 base 使用 `/micro/{code}`，资源代理目录不可拿来代替业务路由。

### 准入与凭据

只解析当前服务端环境中、已启用的 HTML/TRUSTED 应用、匹配编码的 `/micro/{code}`，以及开启代理的环境 URL。上游必须位于 `MICRO_ALLOWED_ORIGINS`；生产只接受 HTTPS。浏览器不能通过请求选择任意上游。

代理不复制请求 Authorization、Cookie、Origin 或用户/组织头，禁用系统 HTTP 代理和自动重定向，每次跳转重新验证来源和目录。响应只选取允许的静态信息，剥离 Set-Cookie、上游 CSP/认证挑战等头。资源是匿名静态内容，业务数据依旧由应用授权和业务 API 保护。

该路径支持 GET/HEAD；不承载业务 API、OAuth、Socket.IO/WebSocket、内部指标或 Vite HMR。业务服务单独接入 `/work-orders-api/`、`/stores-api/` 等网关路径。

### 限制和响应

| 限制 | 当前实现 |
| --- | --- |
| 来源限速 | 每来源每 60 秒 600 次，最多 4096 个跟踪来源 |
| 上游并发 | 24 |
| 超时 | 总请求 8 秒，连接 2 秒 |
| 响应体 | 16 MiB |
| 重定向 | 最多 5 次，每次校验 origin 和目录 |
| 响应策略 | `Cache-Control: no-store`、`nosniff`、匿名 CORS、禁止 worker |

隐藏路径、穿越、双重编码、禁止的 API/内部目录及不支持资源类型在转发前拒绝。保留普通 query 原编码，移除 `__platform_entry`、`__saas_execution`、`__saas_lease`。配置入口本身还禁止 token/session/client_secret 等凭据 query。

上游 404 保持 404。JavaScript、CSS 等必须有对应 MIME；缺失脚本被上游 SPA fallback 成 HTML 时返回 502。超时返回 504，限流返回 429，并发耗尽返回不可用。修改入口后旧 revision 请求失败应重新获取授权上下文，不能自动拼接新 revision。

### 接线与验证

Vite 开发代理和生产网关应将 `/micro-proxy/*` 原样送至 Rust API，不启用 WebSocket Upgrade。`/micro/*` 交给平台 SPA。独立前端镜像对未接线的代理请求返回 404，避免当成宿主导航成功。

在 `backend` 执行：

```powershell
cargo test --locked --bin saas-platform-backend micro_proxy::tests -- --test-threads=1
```

原 `tests/nginx-render-policy.mjs` 当前缺失，不能执行该网关专项；网关需单独验证。Rust HTTP 专项覆盖无凭据、MIME、GET/HEAD、query、404、重定向、大小与响应头。Windows 若 Rust 临时 HTTP fixture 超时，可为测试进程设置 `MICRO_PROXY_TEST_NODE` 为已有 Node 可执行文件的绝对路径，再重跑；它使用真实 Node HTTP fixture 调用相同 Rust 生产逻辑，不修改系统防火墙。测试结果与未运行的数据库/生产接线项见[当前初始化与部署](fresh-installation.md)。
