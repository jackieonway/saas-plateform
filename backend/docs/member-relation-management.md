# 成员关联管理 API

当前后端按精确 `(tenantId, organizationId, membershipId)` 管理员工的完整部门、稳定岗位任职和角色集合。员工关联页面已接入，运行授权统一读取当前成员关系与发布策略。

## 配置与安装

只在任务自有 PostgreSQL 17+ 空库执行当前 `0001_init.sql`，不重写既有 SQLx checksum。

`MEMBERSHIP_RELATIONS_ENABLED` 默认 `false`；仅当 `MEMBERSHIP_LIFECYCLE_ENABLED=true` 时允许显式开启。开关控制管理入口；在线授权读取统一使用成员关系与角色功能。旧账号级角色关联、账号批量员工关联和直接成员数据授权入口已删除路由（不受管理开关影响）。测试使用现有 SSO 员工会话 fixture，不增加产品登录方式。

新初始化、种子和显式菜单同步登记 `system:position:assign`。只向平台根内置超管补齐，普通角色与子组织须经过既有委派配置。

## 路径与权限

员工页面从 GET /api/memberships/capabilities 的 employeeRelations 读取 enabled、canReadDepartments、canReadPositions；角色沿用 canAssignRoles。具体关联 GET 的 canManage 独立控制编辑能力。候选模式开启后，员工行使用“员工关联”维护完整配置，并隐藏原账号级部门岗位、角色写入口；新建员工后再配置关联。字段缺省时保留既有页面行为。

页面显示部门完整路径、主部门、组织级和部门级任职、带时区有效期，以及三类当前有效数和未来峰值 n/8。先预览整组新增、调整、删除和依赖任职的前后状态，再原样提交规范 request。409 后重读；未知结果按原 operationId 查询，404 不授权重发。会话存储仅保留操作类型、编号，按会话、操作者身份、目标成员隔离。组织、会话和身份代际变化阻止迟到响应更新页面。前端专项运行 npm run test:employee-relations；真实平台与普通员工浏览器验证需制定当前计划；[历史隔离集成验证](permission-checks.md#平台权限隔离集成验证)包含已缺失脚本，不能直接执行。

| 方法与路径 | 用途 | 权限 |
| --- | --- | --- |
| GET/PUT `/api/memberships/{id}/departments` | 完整部门配置 | `system:user` + `system:user:write` |
| GET `/api/memberships/{id}/position-assignments` | 完整任职配置 | `system:user` + `system:position:assign` |
| PUT `/api/memberships/{id}/position-assignments` | 保存完整任职 | 上述权限 + `system:user:write` |
| GET/PUT `/api/memberships/{id}/roles` | 完整成员角色配置 | `system:role:assign` |
| POST `/api/permission-previews` | 生成预览 | 对应写入权限 |
| GET `/api/permission-options` | 受控候选目录 | 对应写入权限与委派 |
| GET `/api/permission-operations/{operationId}` | 原成功结果 | 原操作权限与当前目标范围 |

目录参数为 `kind=departments|positions|roles`、`tenantId`、`organizationId`、`membershipId`。岗位目录用途为 `positions`，预览和结果类型为 `position-assignments`。部门与岗位只来自目标组织；部门检查祖先链启用，角色来自同租户合法祖先并检查可委派权限。

目标必须是有效 EMPLOYEE，账号、租户与组织链均有效。普通管理员仅管理当前组织及其下级，同账号的其他身份不带入。自我新增、恢复或扩大来源受限，缩短既有有效期可以收缩来源。角色继续检查内置角色及既有委派上限。部门联动任职另需 `system:position:assign`。

旧账号级角色 GET/PUT、角色反向成员 GET/PUT、账号级成员整组 PUT 已删除路由，与管理开关无关。普通新建成员/账号请求不能同时写入旧部门或岗位字段，先建立成员，再经规范关联预览保存。

## 完整集合与预览

GET 返回 `target`、64 位小写十六进制 `version`、含历史的 `items`、`limits`、`canManage` 和 `readOnlyReason`。每类有效来源最多 8 条，单次请求最多 128 条，正文与响应最多 1 MiB。

写请求只接受以下字段：

- `expectedVersion`：本次 GET 返回的版本。
- `operationId`：客户端生成并保留的 UUIDv7。
- `reason`：1–500 字符，不能含控制字符。
- `items`：必填的完整目标集合；空数组结束当前关联、停用未来关联，保留历史。
- `endPositionAssignmentIds`：部门请求必填数组，其他类型禁止携带。
- `previewToken`：PUT 必填，预览时省略。

每项均含 UUIDv7 `id`、`status`（ENABLED/DISABLED）、RFC3339 `validFrom`、显式可空 `validUntil`。部门另含 `departmentId`、`isPrimary`；任职另含 `positionId`、显式可空 `departmentId`；角色另含 `roleId`。已有记录不能换关联对象，结束历史不能改写。可空字段必须写 null，不能省略。嵌套重复 JSON 字段、重复 ID、重复或重叠来源均拒绝。

先 POST 预览，以下占位符须替换为真实值：

```json
{
  "kind": "departments",
  "target": {"tenantId": "<UUIDv7>", "organizationId": "<UUIDv7>", "membershipId": "<UUIDv7>"},
  "request": {
    "expectedVersion": "<GET返回版本>",
    "operationId": "<新UUIDv7>",
    "reason": "调整员工部门",
    "items": [],
    "endPositionAssignmentIds": []
  }
}
```

预览返回 before/after、依赖任职清单、有效期及规范化 `request`。页面展示联动影响，用户确认后将该 request 原样 PUT 到对应成员子资源；它已填入微秒时间、联动确认 ID 和 previewToken。保存篡改联动确认集合返回 409。预览不改变成员关联。

令牌有效 3 分钟，服务端只存散列，绑定操作者成员/会话/账号与身份代际、精确目标、规范请求摘要和版本。版本覆盖三类关联、目标身份代际、相关目录、组织与租户、操作者权限及管理范围、有效期开始/结束状态。变化后返回 409，须重读并重新预览。

相同 operationId、操作者会话和意图的重放返回原成功结果，不重复写入或审计；同 ID 其他意图返回 409。网络结果未知时先查询原操作结果。404 表示当前身份无可读成功记录，不授权自动重发。不同会话不能查询旧会话结果。

## 事务与数量约束

使用 READ COMMITTED，先取得关系与目录共享的事务顺序锁，再按稳定 ID 锁操作者和目标账号、成员及会话，等待后重查权限。成员生命周期与目录维护在候选开关启用时遵循同一顺序。候选管理事务全局串行，后续有性能证据再缩小锁粒度。

数据库延迟约束扫描当前与未来半开区间峰值，三类分别计数，不按 userId 合并、不截取前 8 条。目录恢复（含部门祖先恢复）复查受影响成员。停用成员不能预存超额关联。复查按检查时刻计算，避免结束旧任职时误计事务开始时仍有效的来源。

同岗位不同任职部门分别计数；空部门任职不匹配部门范围。部门级任职必须由有效成员部门覆盖整个剩余任职区间；部门移除或缩短联动结束/缩短依赖任职。关系、修订、原操作结果与审计同事务，审计报错或静默跳过均回滚。

## 验证入口

测试位于 `src/membership_relation_management/tests.rs`。真实数据库测试默认忽略，不读取 .env，不创建容器。先记录任务自有 Unix socket PostgreSQL 集群，再显式设置 `PERMISSIONS_PHASE03_TEST_DATABASE_URL`（维护库 postgres）和 `PERMISSIONS_PHASE03_TEST_CLUSTER_ID`（system_identifier）。数据目录须位于 `/tmp/rust-saas-phase03-*/data`，socket 与集群身份须匹配。

```sh
cargo test --locked --bin saas-platform-backend membership_relation_management::tests -- --include-ignored --test-threads=1
cargo test --locked --bin saas-platform-backend config::tests::member_relation_candidate_is_isolated
```

每项数据库测试创建独立命名新库，结束时删除。验证结束后核查残余库，停止并删除本次集群、日志及专用构建缓存，保留正式报告。页面及权威读取均已接入；新库受限runtime验证和正式发布边界见[安装指南](fresh-installation.md)。

## 成员关系存储

当前 `migrations/0001_init.sql` 建立多部门、多任职、成员角色、规范功能及其依赖目录；适配器位于 `src/membership_relations.rs`。HTTP由[成员关联管理 API](member-relation-management.md)受控开放；运行权限统一使用当前成员关系与角色功能，员工页面已接入完整关联编辑器。

### 结构与边界

| 表或字段 | 当前用途 |
| --- | --- |
| membership_departments | 具体员工的所属部门、主部门标记、状态及半开有效期 |
| membership_position_assignments | 具体员工的稳定 position_id 和每条来源独立的可空 department_id |
| membership_roles | 绑定 membership_id 的角色关系；定义角色可来自同租户合法祖先 |
| memberships.relationship_version | 独立成员关系修订号，关联变化在同事务推进；不替代 identity_version |
| application_permissions | 与菜单记录分离的 UUIDv7 逻辑功能，application+code 唯一，已退役标识不可恢复或删除 |
| application_permission_dependencies | 显式同应用功能依赖，不从 URL 或 permission 前缀推断 |

规范功能依赖在内置目录中显式登记，运行时处理依赖闭包，不按菜单父子位置推导授权；重复菜单入口共享规范功能排除。

关系的组织一致性由组合外键保证；角色另检查同租户祖先链。CUSTOMER 不能保存员工关系。成员、岗位、部门等关联身份不可原地更换；结束后的记录仍保留，同一对象在相邻有效期可重新建立新关系。

时间按 PostgreSQL 的微秒精度保存，预览摘要及版本统一使用持久化精度，不用 Rust 纳秒时间与数据库返回值做未经规范化的字节比较。

基线需要 PostgreSQL 17+ 的 `btree_gist` 扩展，以 UUID 等值和 `tstzrange(...,'[)')` 排斥约束防止并发重叠。相同成员部门、相同岗位及任职部门、相同成员角色在 ENABLED 时间段内不可重叠；主部门任一时刻最多一个。组织级 NULL 任职部门使用单独排斥约束，不借 SQL NULL 绕过重复限制，也不匹配部门范围。

当前数据库已实现各 8 条与未来区间峰值的延迟约束；管理用例实现任职部门覆盖、部门结束联动、委派、完整 PUT 和审计。底层单行存储不代替管理权限检查，调用方须在同事务中锁成员、重查权限、校验完整目标并审计后提交。

`lock_member` 检查精确租户/组织/成员和身份、关系版本；每个写入重新取得成员行锁并复核版本。`snapshot` 返回全部存储关系和历史，不是有效权限。适配器负责关系存储，不提供账号级合并，也不单独替代运行时授权判断。

### 根组织与初始化

已有 `uq_org_root_per_tenant` 索引保证至多一个实际根。新增延迟约束要求 ENABLED 租户在提交时恰好一个实际根，创建租户和根必须在同一事务；DISABLED 的准备态可暂时无根。根不得单独删除或改挂，组织不得换租户；删除整个租户时允许所属根随其级联删除。

`platform-bootstrap` 的新库事务同时建立超管的候选成员角色和组织级岗位任职，并按精确菜单 permission 初始化逻辑功能。重复入口共享一条逻辑功能，重复初始化保留原 UUID 与退役状态，不产生新授权。开发/测试种子在首次创建数据时同步候选关系，不扫描已有运行库进行回填。

旧 `user_roles` 及单部门/岗位字符串不再是在线授权来源；当前基线已删除旧授权表；成员的展示字段不参与授权。运行时不叠加两套来源、不在权威错误时失败回退。当前基线只用于新安装，既有库不得改写checksum接管。

### 验证入口

原独立测试 `tests/membership_relations.rs` 当前不存在，不能再执行对应 `cargo test --test membership_relations`。现有成员关系管理测试见 [membership_relation_management/tests.rs](../src/membership_relation_management/tests.rs)，前端脚本及运行边界见[成员与管理边界检查](permission-checks.md)。

如需验证数据库约束、并发和受限 runtime，须根据当前源码制定隔离数据库测试计划，并按工作区规则核查数据库归属、临时资源与清理；前端测试不代替数据库验证。
