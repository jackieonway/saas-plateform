# 私有服务接口索引

本文汇总当前源码中可定位的跨服务入口，供开发和排查使用。它是接口导航，不是部署验收报告，也不替代各端实现、配置和服务认证要求。历史 Phase 15、18、19、20、22 的独立合同当前不在工作区；以下索引不能证明原合同的所有字段、故障语义或验收条件已恢复。

## 业务授权与目录

- `POST /api/apps/{appCode}/authorize`：业务资源服务使用独立的 `APP_RESOURCE` Basic 凭据，表单提交原 token、resource 和 action。字段、来源与返回说明见[应用授权契约](application-authorization-contract.md#业务后端授权入口)；实现见 [app_authorize 路由](../src/routes/app_authorize.rs)。
- `POST /internal/platform/apps/{appCode}/members`、`/members/{userId}`、`/organizations`、`/organizations/{organizationId}`：私有目录，参数使用表单，结果带 `resource-directory/1`。成员与组织支持的参数不同，具体字段和限制见[目录路由](../src/routes/resource_directories.rs)及[应用授权契约](application-authorization-contract.md#受控成员查询)。
- 上述业务入口由私有 HTTPS 服务间通道访问，不能根据路径中包含 `/api/` 推断可由公开网关访问。准确网络规则以当前部署配置为准。

## 通知

- `POST /internal/platform/apps/{appCode}/notifications/publish` 和 `/notifications/result` 是私有发布与原操作结果入口；[通知路由](../src/routes/notifications.rs)是请求字段与校验的源码依据，调用边界见[应用授权契约](application-authorization-contract.md)。
- `GET /api/internal/notifications/context-proof` 是通知上下文证明入口，属于服务间调用，不是普通浏览器接口；见[实时通知协议](realtime-protocol.md)和通知路由。

私有通知两个 POST 接口使用相同表单字段 `token`、`resource`、`action`、`request`，拒绝 URL query 和未知字段；`resource` 必须为 `notification`，`action` 必须为 `publish`。`request` 是原通知 JSON 字符串，接受 `idempotencyKey`、`target`、`type`、`title`，可选 `content`、`link`；`target.kind` 为 `USER`、`ORGANIZATION` 或 `TENANT`，具体身份字段见 [PublishBody 和 Target](../src/notifications.rs)。调用者须使用绑定业务应用的独立服务认证，当前权限、组织范围和收件人约束仍由服务端检查，不能根据字段合法性推断有权发布。

`idempotencyKey` 为 1–128 个 ASCII 字母、数字或 `._:-`；`type` 为 `INFO`、`SUCCESS`、`WARNING` 或 `SECURITY`。标题去除首尾空白后须非空且最多 200 字符；内容最多 8192 字符，链接最多 300 字符且必须位于对应应用的 `/micro/{appCode}` 路径内。`result` 只读取与原来源和请求匹配的提交结果；未找到返回 404，相同幂等键用于不同内容返回冲突。成功响应为 `resource-notification/1`，包含 `publication` 与 `expiresAt`；详细鉴权及失败行为以源码为准。

## 登出与监控

- 身份服务提供 `POST /oauth/logout` 与 `POST /oauth/logout/operations/{operation}`，平台接收 `POST /auth/backchannel-logout`。现有字段和行为说明见[身份服务 README](../../../saas-identity/README.md)；路由见[身份协议](../../../saas-identity/src/oidc/protocol.rs)和[平台 BFF 路由](../src/bff/routes.rs)。
- 身份服务提供受保护的 `GET /internal/identity/metrics`；认证及指标实现见[指标 HTTP 路由](../../../saas-identity/src/observability/http.rs)，部署入口见[平台监控说明](../ops/monitoring/README.md)。

身份服务审核同步的 manifest 字段及约束已补入内部接口说明；平台合作方审核管理服务当前仅纳入测试编译，不能据此宣称端到端审核流程可用。投递目标、容量测试及恢复演练的完整历史合同和报告仍缺失。现有[身份内部接口说明](../../../saas-identity/docs/internal-api.md)与源码可用于核对当前行为；涉及实际部署、完整合同或恢复演练时，应补齐相应材料并针对当前版本验证。
