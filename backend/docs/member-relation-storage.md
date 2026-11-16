# 成员关系候选存储

当前 `migrations/0001_init.sql` 包含多部门、多任职、成员角色和逻辑功能目录的候选结构。存储适配器位于 `src/membership_relations.rs` 与其私有 `store` 模块。它尚未接入 HTTP、菜单求值或应用授权，不代表员工页面已支持多部门/任职。

## 结构与边界

| 表或字段 | 当前用途 |
| --- | --- |
| membership_departments | 具体员工的所属部门、主部门标记、状态及半开有效期 |
| membership_position_assignments | 具体员工的稳定 position_id 和每条来源独立的可空 department_id |
| membership_roles | 绑定 membership_id 的角色关系；定义角色可来自同租户合法祖先 |
| memberships.relationship_version | 独立成员关系修订号，关联变化在同事务推进；不替代 identity_version |
| application_permissions | 与菜单记录分离的 UUIDv7 逻辑功能，application+code 唯一，已退役标识不可恢复或删除 |
| application_permission_dependencies | 显式同应用功能依赖，不从 URL 或 permission 前缀推断 |

本阶段只建立依赖存储结构，不按菜单父子位置推导或写入操作的页面依赖；多入口操作的具体依赖图由后续统一求值及合同接入阶段登记和验证。

关系的组织一致性由组合外键保证；角色另检查同租户祖先链。CUSTOMER 不能保存员工关系。成员、岗位、部门等关联身份不可原地更换；结束后的记录仍保留，同一对象在相邻有效期可重新建立新关系。

时间按 PostgreSQL 的微秒精度保存；下一阶段生成预览摘要及版本时应统一使用持久化精度，不用 Rust 纳秒时间与数据库返回值做未经规范化的字节比较。

基线需要 PostgreSQL 17+ 的 `btree_gist` 扩展，以 UUID 等值和 `tstzrange(...,'[)')` 排斥约束防止并发重叠。相同成员部门、相同岗位及任职部门、相同成员角色在 ENABLED 时间段内不可重叠；主部门任一时刻最多一个。组织级 NULL 任职部门使用单独排斥约束，不借 SQL NULL 绕过重复限制，也不匹配部门范围。

各 8 条数量上限、未来区间峰值、任职有效期被所属部门覆盖、部门结束联动、委派、完整 PUT 和审计属于后续管理用例，本适配器不代替这些服务端检查。调用方须在同事务中锁成员、重查权限、校验完整目标并审计后提交。

`lock_member` 检查精确租户/组织/成员和身份、关系版本；每个写入重新取得成员行锁并复核版本。`snapshot` 返回全部存储关系和历史，不是有效权限。适配器不提供账号级合并，不接入正在运行的授权链。

## 根组织与初始化

已有 `uq_org_root_per_tenant` 索引保证至多一个实际根。新增延迟约束要求 ENABLED 租户在提交时恰好一个实际根，创建租户和根必须在同一事务；DISABLED 的准备态可暂时无根。根不得单独删除或改挂，组织不得换租户；删除整个租户时允许所属根随其级联删除。

`platform-bootstrap` 的新库事务同时建立超管的候选成员角色和组织级岗位任职，并按精确菜单 permission 初始化逻辑功能。重复入口共享一条逻辑功能，重复初始化保留原 UUID 与退役状态，不产生新授权。开发/测试种子在首次创建数据时同步候选关系，不扫描已有运行库进行回填。

中间阶段仍由旧 `user_roles`、直接 `membership_data_grants`、单部门和岗位字符串服务现有接口，新表仅为后续候选输入。最终目标由后续统一内核替换旧读取，不把两套来源叠加，不建立失败回退。当前修改只适用于新的任务隔离数据库；不能对已有数据库重写 checksum 或自动升级。

## 验证入口

`tests/membership_relations.rs` 是默认忽略的真实 PostgreSQL 集成测试，要求显式 `PERMISSIONS_PHASE02_TEST_DATABASE_URL`（维护库 postgres、任务自有 Unix socket）和 `PERMISSIONS_PHASE02_TEST_CLUSTER_ID`。测试校验 system_identifier、本地 socket 和 `/tmp/rust-saas-phase02-*/data` 归属，仅创建并删除自己命名的数据库，不读取 `.env`，不启动 Docker。

在事先准备并记录归属的临时集群上设置上述两个变量后运行：

```sh
cargo test --locked --test membership_relations -- --ignored --test-threads=1
```

套件覆盖初始化与重复安装、跨组织/租户/客户关系拒绝、时间段及主部门、NULL 任职去重、并发第二根、根保护、成员身份/关系版本、结束历史、逻辑功能稳定身份和通用结构指纹漂移。测试退出后核查并清理本次数据库与临时集群，不操作现有业务实例。
