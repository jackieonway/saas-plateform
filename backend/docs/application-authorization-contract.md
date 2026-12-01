# 应用授权契约

本文描述平台向 qiankun 微应用及其业务后端提供的现行授权接口。以 `src/app_capabilities.rs`、`src/app_authorization.rs`、`src/app_token.rs`、`src/routes/app_authorize.rs`、`src/routes/app_members.rs` 和 SDK 3.0.0 公共协议为准。

通知的外部 USER 服务端入口见[私有服务接口索引](private-service-interfaces.md#通知)：独立 APP_RESOURCE Basic 服务认证，POST Form 携带原 token 和完整原通知请求；publish 与只读 result 均复验原来源、notification/publish scope、permission 和员工收件人。公开微应用通知入口仍只接受内部 app_session，MACHINE 与 CUSTOMER 不能发布员工提醒。

## 身份与调用方

平台会话、普通 OAuth 令牌、应用专用令牌具有不同用途。壳通过 `POST /api/apps/session-token`，使用当前平台会话和 `{ "appCode": "work-orders" }` 获取短期应用令牌。该内部 `app_session` 能力绑定用户、租户、所选组织、应用、父平台会话和唯一 `jti`，由独立摘要账本保存原始代际，最长 300 秒且不晚于父会话到期。qiankun 的挂载属性由 SDK 3.0.0 承载；令牌不应出现在入口 URL、路由查询串或审计明文中。

应用令牌每次使用都要验证数据库状态：账户和原身份来源启用、应用启用、租户与完整组织链有效、直接成员关系存在、租户及组织均授权该应用、父会话未撤销且未到期，以及令牌记录未撤销。仅验 JWT 签名不能证明当前授权仍有效。

## 获取当前应用上下文

```http
GET /api/apps/work-orders/context
Authorization: Bearer <application-access-token>
```

成功响应是上下文本身，字段如下。

| 字段 | 含义 |
| --- | --- |
| `contractVersion` | 当前为 `1.0`，是授权上下文契约版本，与 SDK 包版本不同 |
| `contextVersion` | 当前权限投影的 SHA-256 版本，用于检测变化，不是凭据 |
| `expiresAt` | 不晚于令牌到期、响应生成后30秒及最早授权来源截止 |
| `appCode`、`application` | 应用代码、ID、名称及当前环境的入口元数据 |
| `user`、`tenant`、`organization` | 当前应用身份，不从客户端提交的 ID 推导 |
| `roles` | 当前应用有效角色的最小信息 |
| `permissions` | 有效菜单和按钮导出的操作权限字符串 |
| `organizationScopeIds` | 组织硬边界；平台租户根组织返回 `null`，其他上下文返回当前有效组织子树 |
| `menus` | 当前应用的有效菜单树 |

`application` 包含 `runtimeMode`、`entryType`、`entryUrl`、`deploymentVersion` 和 `entryVersionId`。现行独立微应用使用 `TRUSTED + HTML`。环境 URL 入口的 `deploymentVersion` 为 `null`，`entryVersionId` 是 URL revision；版本发布使用 release 的版本和 ID。入口选择规则见[环境 URL 入口](environment-url-entries.md)。

上下文在一次数据库语句快照中组装，再独立读取最新投影和令牌状态；不一致时有限重试，无法证明一致则返回 503。`contextVersion` 相同不能省略后续请求的撤销检查。客户端不能将 30 秒过期时间解释为后端 30 秒授权缓存许可。

## 业务后端授权入口

```http
POST /api/apps/work-orders/authorize
Authorization: Basic <base64(resource_service_id:resource_service_secret)>
Content-Type: application/x-www-form-urlencoded

token=<application-access-token>&resource=ticket&action=read
```

该 POST 是服务间私有端口，必须从已配置且受网络访问控制的私有 HTTPS origin 调用；平台公开浏览器网关对此路径返回 404。门店／工单的 `PLATFORM_API_ORIGIN` 指向该私有入口，证书覆盖实际主机名，并由 `PLATFORM_CA_CERT_FILE` 验证信任链。私有入口只允许对应业务的准确方法和路径；浏览器的 `/api/apps/session-token`、`/context` 和内部能力目录不因此关闭。

请求体只接受 `token`、`resource`、`action`，上限 32 KiB。调用者必须来自 `platform_resource_services`，用途为 `APP_RESOURCE`，绑定目标业务应用、准确 audience 和资源动作 allowlist。其服务凭据不是 OAuth 客户端凭据。内部能力与外部 canonical opaque Access Token 由独立验证器处理，先按能力摘要账本分类；已登记但撤销的能力不会转入外部验证。服务端同时检查：

1. 服务的目标业务应用、路由 `appCode`、准确 audience 和 `platform_resource_bindings` 的 canonical resource/scope 相互匹配。OAuth 调用者应用 ID 与目标业务应用 ID 分开处理。
2. 上下文包含 `${resource}:${action}` 操作权限。
3. 响应前重新验证服务密钥代际、启用状态、用途、资源映射及原始凭据期限。外部 token 还须两次在线验证身份来源，内部能力须新鲜验证原 BFF 与当前成员/应用。

成功返回 `contractVersion: "resource-authorization/1"`。共同字段为 `issuer`、`tokenUse`、`subjectMode`、`targetApplicationId`、`resource`、`action`、`audience` 和 `expiresAt`。

USER 返回 `principal`（内部 `userId`、`membershipId`、`memberType`、`identityVersion`、`accountVersion`、`tenantId`、`organizationId`）、`context`（仍为公开上下文 `1.0`）及最小 `introspection`。外部 token 另含 `clientId` 与 `sourceApplicationId`，其 `introspection.sub` 保持公开 opaque subject，不能解析为 UUID。内部 `app_session` 的 `introspection.client_id` 是 `app.code` 内部引用，不是 OAuth client；该字段不属于 SDK MicroProps。

MACHINE 返回独立 `delegation`，包含明确登记的源 canonical client／调用方应用、目标业务应用、租户、组织、资源动作、范围和代际。它没有 `principal`、`context`、`sub` 或任何虚构用户／成员。未登记唯一有效委托、错原凭据代际或范围越界均拒绝；人员写操作可由资源服务明确拒绝。业务后端仍须将 USER 操作权限与组织硬边界或 MACHINE delegation 落实为自己的 SQL 过滤，并验证具体记录的租户、组织和所有者。

私有入口与源码位置见[私有服务接口索引](private-service-interfaces.md#业务授权与目录)；原完整合同缺失，具体字段须对照实现。

## 组织硬边界

操作权限决定能否执行动作，组织硬边界（`organizationScopeIds`）决定能影响哪些组织：平台租户根组织返回 `null`（整租户），其他上下文返回当前有效组织子树。角色继承不会自动扩大硬边界。业务后端应把该边界与操作权限一起落实为自己的 SQL 过滤。

## 受控成员查询

`GET /api/apps/{appCode}/members` 和 `GET /api/apps/{appCode}/members/{userId}` 使用应用 Bearer 令牌。必须提供 `resource`、`action`、`organizationId`，且上下文包含对应 `${resource}:${action}` 操作权限。普通 permission 不自动开放成员目录。

列表另接受 `page`（1–1000000，默认 1）、`size`（1–50，默认 20）和 `q`（最多 100 字）；单成员校验不接受分页或搜索参数。服务端按组织硬边界约束可选组织，并检查目标组织、成员和两级应用授权。返回前再次校验授权变化，调用方只能使用接口提供的最小成员信息。

成员目录可用于经登记的联系人选择或只读成员查看。门店使用 `store/create`、`store/update` 校验营业联系人，使用 `store-staff/read` 读取平台门店成员；这些查询不会建立或修改组织成员关系。

独立资源后端携带 canonical opaque token 时，使用私有 POST `/internal/platform/apps/{appCode}/members` 或 `/members/{userId}`，以独立服务 Basic 认证，表单携带 `token`、`resource`、`action`、`organizationId` 和可选分页。响应为 `resource-directory/1` 包装及原目录 `data`；MACHINE 不能访问人员目录。公开 GET 的 Bearer 接口仍仅支持内部 `app_session`。私有组织目录对应 `/internal/platform/apps/{appCode}/organizations` 和 `/{organizationId}`。字段与检查点可对照[私有目录路由](../src/routes/resource_directories.rs)；原完整合同缺失。目录响应只能用于受控引用，不能单独授权后续写入；业务服务必须在自己的提交前复验原 operation 和身份来源。

## 受控组织查询

平台组织管理维护 STORE 门店身份；应用通过独立用途控制的 `/api/apps/{appCode}/organizations` 与单项端点读取新鲜组织元数据，不复用平台管理树，也不扩充 MicroProps。目录证明不代替业务服务自身的记录约束。完整 DTO、3 秒绝对窗口和总部范围规则见[应用受控组织目录](#应用受控组织目录)。

## 失败处理与验证

业务 API 使用 `{ "code": "...", "message": "..." }`：401 为令牌或客户端无效，403 为操作权限缺失，404 为目标不可见，400 为未登记用途或参数错误，429 附带 `Retry-After`，503 表示未能及时证明新鲜授权。业务后端在这些失败情况下应终止当前操作。

授权任务受 `APP_AUTHORIZATION_MAX_CONCURRENT`（默认 32）和 `APP_AUTHORIZATION_TIMEOUT_MS`（默认 5000）限制。令牌内省另有客户端与来源预算，见 [OAuth 签发](oauth-issuance.md)。

回归依据包括 `src/authorization_isolation_tests.rs`、`src/notification_tests.rs`、`src/public_contract_tests.rs` ；原独立 `tests/authorization_policy.rs` 已不存在。数据库测试会创建和删除隔离数据库，按[开发文档](development.md)配置测试数据库后显式运行 ignored 测试。


## 唯一授权来源与资源协议限制

角色仅供功能；权威来源绑定具体 `(tenantId, organizationId, membershipId)`。权威读取失败拒绝，不使用旧的更大缓存。

现行 wire 为context1.0、SDK3.0.0、MicroProps2.0。

平台通用仅实际平台租户唯一根且须有操作功能；租户通用仅资源租户唯一实际根、同租户，首批白名单为空。树裁剪、继承角色、同账号其他根身份不产生通用资格。详见[候选回退](permission-checks.md#平台权限候选核验正式发布与回退)。

## 应用受控组织目录

门店身份由平台组织管理维护，`organizationType=STORE` 表示门店组织。平台负责名称、编码、层级、地址、联系方式、组织状态和成员；门店应用只维护营业扩展、日报和统计。全新 `0001_init.sql` 基线直接建立 STORE 类型及当前组织约束。

### 边界与用途登记

组织管理的 `/api/organizations/tree` 需要平台会话和 `system:organization`，包含管理资料，不能用作应用业务目录。本接口使用应用专用 Bearer token，不扩充 SDK 3.0.0 的 MicroProps 2.0，也不把平台管理会话或客户端 secret 交给微应用。

目录查询要求上下文包含 `${resource}:${action}` 操作权限（如 `store:read`），并受组织硬边界（`organizationScopeIds`）约束；普通 permission 不自动开放目录。当前只允许 `organizationType=STORE`。

门店应用按实际使用登记 `store/read|create|update`、`store-staff/read`、`store-daily-report/read|create|update`；每个接口必须使用正在执行的资源动作查询，不能用 store/read 的目录证明执行日报写入。这里只登记查询用途，不自动给任何用户增加 permission。

### HTTP 契约

```http
GET /api/apps/stores/organizations?resource=store&action=read&page=1&size=20&q=门店
Authorization: Bearer <stores-application-token>

GET /api/apps/stores/organizations/<organization-id>?resource=store&action=update
Authorization: Bearer <stores-application-token>
```

resource/action 必填。列表 page 默认 1、范围 1–1000000；size 默认 20、范围 1–50；q 在修剪后最多 100 字，按名称或编码的字面子串搜索。单项不接受分页或搜索。未知字段、tenantId、organizationType 等调用方范围覆盖参数会被拒绝；目录固定为用途已登记的 STORE。

单项及列表每条 record 形状如下，UUID 和时间仅为示例：

```json
{
  "contractVersion": "1.0",
  "contextVersion": "<current-authorization-context-version>",
  "id": "019a0000-0000-7000-8000-000000000002",
  "tenantId": "019a0000-0000-7000-8000-000000000003",
  "parentId": "019a0000-0000-7000-8000-000000000004",
  "name": "示例门店",
  "code": "STORE-A",
  "organizationType": "STORE",
  "status": "ENABLED",
  "path": "总部 / 示例门店",
  "province": "浙江省",
  "city": "杭州市",
  "district": "西湖区",
  "township": "",
  "village": "",
  "address": "示例地址",
  "contactName": "门店联系人员",
  "contactPhone": "",
  "contactEmail": "",
  "revision": "<64-lowercase-hex-directory-row-revision>",
  "expiresAt": "2026-10-24T00:00:00.000Z"
}
```

列表 envelope 为 `contractVersion`、`contextVersion`、`expiresAt`、`records`、`total`、`page`、`size`。parentId 可为 null。目录包括尚未建立营业扩展的 STORE 组织，平台不读取门店业务数据库。

最多计入 10000 个匹配组织；超限要求收窄查询，不静默截断。单次响应最多 1 MiB。这里不返回角色、成员清单、菜单授权、管理计数或组织版本写入能力。

### 每次请求的授权与新鲜度

请求同时要求当前应用 permission、当前有效成员身份、同租户、组织硬边界和已登记的组织目录用途。当前基线不提供 dataGrant 数据权限策略。目标 STORE 及完整祖先链必须启用且未到期，租户与目标组织都必须授权当前应用。

总部可以在自己的组织上下文读取下属 STORE（硬边界内），无须加入每家门店或切换到门店会话。默认组织上限是当前组织；平台租户根为整租户。这不证明业务 owner，也不允许根据元数据创建子组织营业档案或选择跨组织联系人。业务服务仍需将 tenant、组织上限写入自己的 SQL 条件，新增档案、联系人及成员选择另执行当前组织目标约束。

平台先组装目录投影，再独立重验应用授权上下文和目录投影。目标改类型、禁用、到期、撤销应用授权或目录元数据变化，不会继续返回原结果。中途变化导致无法证明一致时返回 503；不存在、非 STORE 或越界目标统一 404。

`expiresAt` 不晚于请求开始后 3 秒、上下文期限、应用 token 期限、目标租户及组织祖先期限。业务调用方必须从 HTTP 开始计绝对窗口，包含响应传输及后续数据库/锁等待；不能在收到响应时续期，不能正向缓存到下一业务请求。

业务授权和 lookup 的 `contextVersion` 必须一致；否则原 SQL 可能仍使用变更前的数据范围，应终止并重新取得整套授权。分页收集须保持同一 contextVersion，并取所有页最早到期时间。统计和总数必须先与有效 STORE 集合相交再计算，不能先聚合后隐藏。跨平台/业务库不存在全局事务，短期证明不承诺跨库原子撤销。

组织改类型或删除后，营业扩展和日报历史由业务服务保留并停止通过当前门店接口读写；不跨服务直连数据库或建立跨库外键。业务历史归档访问需要单独定义明确权限。

### 验证

`src/app_organizations.rs` 内的单元测试验证组织硬边界的解析与拒绝语义。测试不读取 `.env`，不使用业务 preview 库作为测试数据表。

```powershell
cargo test --locked app_organizations
cargo test --locked organization_lookups
cargo test --locked app_organizations_tests -- --ignored
```

完整功能授权模型见[应用授权契约](application-authorization-contract.md)。
