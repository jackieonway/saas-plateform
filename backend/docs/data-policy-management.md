# 公共数据策略管理

公共策略管理沿用 MEMBERSHIP_RELATIONS_ENABLED 显式开关，必须同时 MEMBERSHIP_LIFECYCLE_ENABLED=true。运行时采用成员角色、有效任职和发布策略统一求值。

## 基线与边界

当前 0001 包含 data_policies、data_policy_revisions、data_policy_rules、position_data_policies，以及预览凭证和原操作结果。草稿完整替换，发布复制为不可变 revision 和 rules；数据库触发器拒绝修改或删除发布内容，主键保证同版本同 resource/action 唯一。同组织组合外键限制岗位引用。

读取要求 system:data-policy:read 和 DATA_GRANT_POLICY.managementScopes.read；非平台根额外限制当前租户及当前组织子树。写入分别要求 system:data-policy:write、system:data-policy:publish、system:position:data-policy，并且必须实际平台租户根及 managementScopes.write。所有变更还需读取目标与预览，返回 canManage 不授予权限。新敏感权限仅初始化平台根内置超管，普通角色仍需显式委派。

## 请求流程

GET /api/data-policies?organizationId=…&offset=0 返回创建集合版本；GET /api/data-policies/{id} 返回当前草稿、发布版本、引用及版本。GET /api/positions/{id}/data-policies 返回岗位聚合；GET /api/data-policies/{id}/references 查询引用。每页最多50，组织最多128策略，发布/启用最多128岗位引用，影响人数最多10000并明确截断标记；超过1MiB聚合拒绝，不截断后保存。

POST /api/permission-previews 正文为 {kind,target,request}。kind 使用 policy-create、policy-draft、policy-publish、policy-status、policy-links；target 为创建 organizationId，其他为 policyId 或 positionId。request 含 expectedVersion、operationId（UUIDv7）、reason 和完整目标字段。预览返回规范 request、before/after、impact、previewToken、expiresAt。POST /api/data-policies/{id}/preview 为发布专用预览。

确认后原样提交 request：

| 方法 | 路径 | 完整目标字段 |
| --- | --- | --- |
| POST | /api/data-policies | organizationId、applicationId、name、code、rules |
| PUT | /api/data-policies/{id}/draft | name、code、rules |
| POST | /api/data-policies/{id}/publish | draftVersion |
| PUT | /api/data-policies/{id}/status | status（ENABLED/DISABLED） |
| PUT | /api/positions/{id}/data-policies | policyIds，空数组解除全部 |

所有保存需 previewToken。预览3分钟，绑定会话、成员、身份/账号代际、版本和意图摘要；仅存散列。事务采用既有关系顺序锁，锁定操作者账号、会话和成员，提交前重新验证。变更、修订、审计、原操作结果同事务；审计抛错或静默跳过均回滚。409重读后重新预览。结果未知只查询 GET /api/permission-operations/{operationId}，原编号同意图恢复结果，其他身份和意图拒绝；404不授权重发。

## 条件及兼容门禁

规则格式为 {resource,action,allow:{anyOf:[{allOf:[condition]}]}}。最多128规则、16组、每组16条件、集合256对象；空 anyOf 无允许来源，空 allOf 拒绝。未知字段、递归、SQL、未登记条件、重复 pair 和越界对象拒绝。

system 应用开放 ORGANIZATION 域 employee-member/read、employee-member/detail、customer-member/read、customer-member/detail。read 对应列表查询，detail 对应详情查询，分别求值；没有对应来源的接口拒绝数据访问。组织条件为 CURRENT_ORG、CURRENT_ORG_SUBTREE、TENANT_WITHIN_CEILING 和 ORGANIZATION_SET；员工另支持 MEMBER_DEPARTMENTS、MEMBER_DEPARTMENT_SUBTREES、ASSIGNMENT_DEPARTMENT、ASSIGNMENT_DEPARTMENT_SUBTREE、DEPARTMENT_SET，target 固定 MEMBER_DEPARTMENTS；本人条件为 SUBJECT_RELATION/MEMBER_SELF。指定组织限制策略组织子树，指定部门限制策略同组织有效部门。条件由权威内核求值。

外部应用仅支持已在 DATA_GRANT_POLICY 登记 pair 和 scope 的组织关系恒等投影：CURRENT_ORG → ORG，CURRENT_ORG_SUBTREE / TENANT_WITHIN_CEILING（裁剪于成员子树）→ ORG_SUBTREE。组织来源取并集后输出每 pair 唯一 grant，空来源不授权；SELF、组织集合、部门和交集无完整等价证明则拒绝发布、启用或关联。能力收紧后的存量不兼容来源在运行时返回 503，不宽化或停用整个应用，不改动下游。

## 验证

条件单测在 data_policies/model.rs；真实 API/数据库检查复用 membership_relation_management/tests.rs 的任务自有集群 harness，测试名 phase05_policy_lifecycle_immutability_scopes_audit_and_recovery。该 harness 仅接受 /tmp/rust-saas-phase03-*/data 下的显式 Unix socket 集群及匹配 system_identifier，不读取业务 .env，不创建容器。运行时显式设置 PERMISSIONS_PHASE03_TEST_DATABASE_URL 和 PERMISSIONS_PHASE03_TEST_CLUSTER_ID，再运行 cargo test --locked --bin saas-platform-backend phase05_policy -- --include-ignored --test-threads=1。测试各自建库并删除；外层必须 finally 停止并清理自有集群和日志。

## 数据权限页面与受控目录

独立菜单「数据权限」对应 `/system/data-policies`，使用 `system:data-policy:read`。岗位管理中的「数据权限」可审阅或替换该岗位的完整策略集合；角色管理维持原有功能权限职责。旧直接授权 API 已移除；成员有效权限已提供独立管理读取API与精确成员查询页面；员工入口和查询页复用唯一个人收缩编辑器。

- `GET /api/data-policies/catalog` 返回显式读取范围内的组织及完整路径；非平台根同时受当前租户及组织子树限制。
- 组织目录同时返回 `tenantName`、`tenantId`、`parentId` 和根到当前组织的 `organizationAncestors`。策略所属组织和成员有效权限的目标组织共用租户组织树；范围外的祖先只作不可选目录，选择仍提交允许读取的组织 ID。搜索保留祖先层级，门店身份的完整路径与树中层级一致。
- 查询接口工作区的菜单目录复用侧边栏的当前身份导航证据及 `navigationMenuTree`，对齐可见菜单、名称、顺序和父子层级，再按菜单 ID 挂载查询接口；隐藏菜单、无权访问的菜单及平台专属页面不会从完整管理目录回填。目录可逐级折叠。
- 接口新增与维护弹窗中的所属菜单按后台 `parentId` 和目录顺序显示树形选择，目录仅作分组，具体页面菜单可选。搜索保留祖先，切换应用后清空原菜单选择，提交仍使用原菜单 ID。
- `GET /api/data-policies/catalog?organizationId=…` 返回该目标的应用、已登记资源操作及条件、组织与部门对象路径和 `canPublish`。应用级 `publishable` 表达候选消费者兼容状态，不表示调用者拥有发布权限。
- 岗位关联使用历史发布名称 `published_name`，不会将未发布的改名显示为岗位所引用的名称。影响摘要包含岗位名称和有界成员计数（包括历史与排期），展示组织、租户和应用上限；实际数据裁剪由运行时内核执行，个人收缩预览返回完整前后解释。
- 页面提交服务端返回的规范预览请求。本地编辑使旧预览失效；冲突后重读；未知结果仅保存操作编号和目标并查询原回执。

前端专项：`npm run test:data-policies`。隔离 PostgreSQL 18 菜单与目录查询验证：`python3 tests/phase06_policy_catalog.py`（在后端目录运行，独立 Unix socket 集群，退出时停止并清理）。

## 应用、菜单和查询接口目录

数据权限主页按应用 → 菜单 → 查询接口展示。选择具体接口后，只编辑该接口的规则；同一策略内其他接口的规则随完整快照保留。发布页展示完整策略，岗位关联仍使用完整 policyIds。目录返回 `applications[].menus[].queries[]`：包含接口中文名、HTTP 方法、路径及精确 resource/action。未接入过滤的菜单标记“未接入”，不会提供无效的保存入口。

原生系统当前登记：

| 菜单 | 查询 | 方法及路径 | 策略键 |
| --- | --- | --- | --- |
| 员工管理 | 员工列表查询 | GET /api/memberships，memberType=EMPLOYEE | employee-member/read |
| 员工管理 | 员工详情查询 | GET /api/memberships/{id}，目标为员工 | employee-member/detail |
| 客户管理 | 客户列表查询 | GET /api/memberships，memberType=CUSTOMER | customer-member/read |
| 客户管理 | 客户详情查询 | GET /api/memberships/{id}，目标为客户 | customer-member/detail |

后端 `data_policies/query_catalog.rs` 登记原生查询，`membership_lifecycle/service.rs` 在列表与详情 SQL 中分别传入对应 action。列表行与 total 使用相同过滤；详情越界返回404。原菜单功能授权、租户和组织上限同时成立。个人保留、排除与关闭也按接口分别生效。

外部应用可以在 `DATA_GRANT_POLICY.applications[].queries` 补充菜单与查询接口信息；resource/action 必须已在该应用 capabilities 登记，消费者必须实际执行同一权限校验。示例（添加到已有 application 项）：

```json
{"queries":[{"menuPath":"/tickets","name":"工单列表查询","method":"GET","path":"/api/tickets","resource":"ticket","action":"read"}]}
```

菜单路径须与该应用现有 MENU 一致。未登记的资源不会因为添加目录描述而获得查询授权。外部应用继续只开放其已证明可执行的组织条件。

## 初始化与增量

全新安装只执行当前结构基线 `migrations/0001_init.sql` 和显式初始化 `initialization/0001_platform.sql`。初始化为默认超管建立角色、岗位、任职及四项成员查询规则；重复执行不重复创建账号或授权。本项目不提供旧权限模型增量升级或运行时补权。

已有安装更新时，先构建支持 `detail` 的新后端，停止旧平台进程，执行增量 SQL，再启动新后端；不要让旧后端读取含新动作的策略。该脚本显式执行，不清空数据库。

旧 `/api/data-grants` 系列、`/api/roles/{id}/users`、`/api/users/{id}/roles`、`/api/users/{id}/memberships` 已从路由与客户端删除。纯 API 路由对这些路径返回404；合并静态文件服务的部署对非 GET 请求可能返回405，此响应来自静态资源服务，不代表保留了旧处理器。员工的部门、任职和角色通过 `/api/memberships/{id}/...` 的预览及完整集合写入。

专项验证：前端 `node --test tests/query-permissions-render.mjs`；后端纯求值验证 `permission_evaluation::tests::list_and_detail_queries_do_not_borrow_each_others_scope`；隔离数据库 `python3 tests/query_permissions_acceptance.py`。脚本只创建任务专用 PostgreSQL 集群，finally 停止并删除集群和日志，不使用 Docker；可传入已编译测试二进制，运行真实快照与 SQL 过滤验证。

## 独立接口管理

接口维护入口已迁移到“平台配置 → 接口管理”（`/system/api-catalog`），数据权限页只选择候选项和配置范围。后台 API 以 `/api/interface-catalog` 为前缀：目录读取、菜单权限树、登记、设置、菜单引用与执行核验分别独立授权。普通登记和设置请求不能提交 `integrationStatus=READY`，核验状态仅由授权核验流程写入。

目录按“应用 → 目录 → 页面/按钮 → 业务操作”展示。HTTP 端点支持 GET/POST/PUT/PATCH/DELETE；同一应用、方法、规范路由模板及业务变体只登记一次，多页面/按钮通过引用共享。一个操作只有一个“支持数据权限”标识，共享引用沿用同一值。未选择支持的接口不进入新配置候选；支持但处于 `PENDING`/`INVALID` 的接口可以配置草稿，发布、启用和岗位关联统一被拒绝，`READY` 才允许生效。登记、配置和核验事实彼此独立，平台不替第三方证明实际过滤。

平台自身接口在 `database::interface_catalog::NATIVE_API_DECLARATIONS` 集中声明，服务启动时按声明同步到 `system` 应用目录：新增声明会新增 `NATIVE` 端点及业务操作，删除声明会按操作编号、方法和路径移除失效操作，再清理无操作引用的原生端点。同步只管理 `NATIVE` 端点，不删除手工或第三方接口，也不会把同路径的手工端点改写为原生来源；管理员填写的名称、菜单引用、支持标识和核验状态保持不变。平台自有操作编号使用 `native-` 保留前缀，启动同步据此识别需要随声明清理的业务操作。以后平台新增或删除接口时，应同时维护该声明清单。

平台根管理员使用 `system:interface`、`system:interface:write`、`system:interface:verify` 分别读取、维护和核验。获授权的应用接入方在 `DATA_GRANT_POLICY.applications[]` 中通过 `catalogMaintainers` 维护本应用目录，通过 `catalogVerifiers` 提交本应用核验结果；凭证中的应用 ID 必须匹配目标应用，且不能跨应用操作。租户策略管理权限不自动获得接口目录维护权。

```json
{"applications":[{"applicationId":"019a0000-0000-7000-8000-000000000001","capabilities":[],"catalogMaintainers":["019a0000-0000-7000-8000-000000000002"],"catalogVerifiers":["019a0000-0000-7000-8000-000000000003"]}],"managementScopes":[]}
```

平台原生通知发布 `notification/publish` 使用同一规范角色、岗位策略与个人收缩；只登记组织关系和指定组织条件。成员查询接口目录仍为列表、详情四个读取键。新建组织关系条件默认含下级，显式本级条件用于收窄；没有公共岗位来源仍不授权。
