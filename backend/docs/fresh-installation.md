# 全新安装与数据库边界

本系统从当前空库基线开始，不再保留旧版本数据库的就地升级、UUID 重编号或迁移历史接管。旧库不能通过删除 `_sqlx_migrations` 或改写 checksum 冒充新库；重建必须明确指定目标库，由管理连接执行。

| 数据库 | 建表归属 | 初始化文件 |
| --- | --- | --- |
| 平台共享库 | 平台 canonical migration job；身份和平台分别使用受限运行角色 | `saas-plateform/backend/migrations/0001_init.sql` |
| 门店库 | 门店 API | `saas-stores/backend/migrations/0001_stores.sql` |
| 工单库 | 工单 API | `saas-work-orders/backend/migrations/0001_work_orders.sql` |
| 客户门户库 | 客户门户 BFF | `saas-customer-portal/backend/migrations/0001_customer_portal.sql` |

身份服务使用共享库中的账号、SSO 与统一认证 `auth_*` 模型，包括唯一应用投影／客户端／凭据、资源和 scope、同意、pairwise subject、授权请求／code、grant、opaque Access Token、refresh family、密钥生命周期和可靠投递。平台 runtime 无权直接读取或写入身份私有表。通知服务只使用平台通知数据。

当前 canonical `0001` 已删除旧 `oauth_*`／`oidc_*` 登记、签发、consent/token 运行表及其桥接函数和 ACL；新库只建立统一体系。管理命令收据与平台 intent 分别使用 `identity_auth_command_receipts`、`platform_auth_command_intents`，保留原 operation、摘要与来源 fence，不构成第二个登记权威。平台内部 BFF 会话、`platform_app_capabilities` 与 `platform_resource_services` 分别承担会话、内部应用能力和私有调用方登记。

## 初始化顺序

1. 完整多服务部署时明确四个数据库的环境、名称和专属账号；仅验证平台权限时只创建任务自有的平台共享空库，不因此创建或修改下游库。不要将库名、密码或账号从旧环境隐式继承到新环境。
2. 在平台 `backend` 目录，以明确的进程 `DATABASE_URL`、`BOOTSTRAP_ADMIN_PASSWORD` 执行 `cargo run --locked --bin platform-bootstrap`，一次完成当前结构基线和平台基础数据初始化。若部署作业需要单独建表，可用 `platform-migrate`；该命令仍只建表，不启动 HTTP、不导入数据，也不创建用户或演示业务数据。
3. 在门店、工单 `backend` 目录分别以专属 URL 执行 `stores-migrate`、`work-orders-migrate`。完整命令和环境变量见各项目 README。客户门户在完整配置校验后应用自身 SQLx 基线；也可由统一发布作业调用其同一迁移文件。
4. 平台基础数据准备后，登记固定 HTTPS issuer、独立签名密钥、分别为平台员工和门户客户登记的独立 WEB_BFF / USER / PLATFORM_CONTEXT RP、精确 callback、CA 和不同用途的服务凭据，再完成运行角色权限交接。表结构存在不代表 RP 和业务授权已登记。
   - 平台菜单、按钮及超管授权的唯一初始化清单是 `backend/initialization/0001_platform.sql`。开发中新增菜单或权限时，在该文件的 `MENU`/`BUTTON` 清单中登记；初始化事务会自动生成应用权限目录、权限依赖，并将全部菜单授权给平台内置 `super_admin`。
   - 已初始化环境使用 `platform-sync-menus` 同步当前菜单目录，并为平台根内置超管补齐对应授权；该命令不删除既有业务数据。
   - `platform-admin` 默认岗位、`super_admin` 默认角色、admin 的员工任职及默认成员读取数据策略由同一次初始化事务建立，避免出现“有超管账号但无岗位、角色或数据来源”的半初始化状态。
5. 在共享平台库完成[运行角色交接](../ops/identity-deployment/README.md)，再用只读 readiness 验证启动身份和平台 runtime。独立部署的 runtime 不代替迁移作业执行 DDL。
6. 使用新数据库分别启动业务 API、客户门户与通知服务，最后启动宿主和所需微应用。

每个库的 SQLx 历史仅有版本 1 和当前文件的 SHA384 checksum。首次建表具有事务边界；再次启动校验同一基线，不重新生成业务数据。工单和门店还核对表、字段、约束、索引、触发器和函数的结构指纹；漂移必须显式处理，不能重新签认旧状态。

## 新库约束

所有应用生成的标识使用 UUIDv7 和 RFC variant，数据库不依赖 PostgreSQL 18 的 `uuidv7()`。建议 PostgreSQL 17 或更新版本。成员键为 `(user_id, organization_id, member_type)`，不需要旧成员收缩工具或阶段 receipt。

当前基线包含按组织归属的 `positions` 岗位目录，岗位名称和编码在组织内唯一。员工岗位由目录选择，初始化超管和组织联系人管理员的默认岗位同时登记目录；普通客户不具有员工部门或岗位。旧结构库缺少该表时须按本流程建立当前新库，不能通过改写 `_sqlx_migrations` 接管。

当前 `0001` 包含[成员关系存储](member-relation-storage.md)、公共数据策略、岗位引用、成员功能排除/数据收缩与规范功能目录。运行授权已统一使用当前成员角色、有效岗位任职与发布策略；无公共来源不授予数据，初始化超管的功能菜单也不自动创建全部业务数据策略。旧账号关联及直接数据grant接口已移除，不因关闭管理开关恢复。ENABLED租户及唯一实际根须同事务创建，根不可单独删除或改挂。管理入口默认关闭，显式开启要求 `MEMBERSHIP_LIFECYCLE_ENABLED=true` 与 `MEMBERSHIP_RELATIONS_ENABLED=true`，并配置精确 `DATA_GRANT_POLICY.managementScopes`；未配置范围保持拒绝。

平台会话必须具有真实 BFF/OIDC 绑定；schema 不预建旧控制台 OAuth 客户端，也不导入旧账号、会话、令牌、审计、工单或门店记录。平台租户、根组织、超管及基础菜单授权由显式初始化步骤创建，RP 和业务授权按实际部署另行登记。

## 平台租户与超管初始化

初始化数据语句为 [`initialization/0001_platform.sql`](../initialization/0001_platform.sql)，由 `platform-bootstrap` 校验／应用当前结构基线后，在事务内执行，与只建表的 `migrations/0001_init.sql` 分开。该命令应在 SSO 权限交接前使用数据库管理连接执行；认证中心和平台的受限运行账号不负责初始化。

首次执行创建：平台管理租户（`admin-tenant`）、平台总部根组织（`HQ`）、一个超管账号、该账号的员工成员关系及 `super_admin` 角色，以及系统管理／消息中心应用和完整的基础菜单授权。生成的标识均为 UUIDv7，不创建演示租户、普通账号、OAuth 客户端或登录会话。

同一初始化事务还导入仓库内置的 2023 版行政区划目录，共 665,923 条，含国家节点及省、市、县、乡、村五级区划；无需下载或执行原始转储文件。地区导入失败会连同租户、账号和授权一起回滚。已标记导入的版本再次初始化时保留其地区编辑和删除状态，不重复导入。初始化菜单包含“平台配置 → 地区管理”和“开放平台 → 设备与会话”，及会话吊销按钮的完整授权。

`DATABASE_URL` 和 `BOOTSTRAP_ADMIN_PASSWORD` 必须通过进程环境提供，`BOOTSTRAP_ADMIN_USERNAME` 默认 `admin`。密码至少 12 位，包含大小写字母、数字和符号；使用带随机盐的 Argon2id 保存，命令不会输出密码或摘要。可在 WSL zsh 中执行：

```zsh
# DATABASE_URL 已由当前部署提供，准确指向本次专用的平台共享库。
read -rs 'BOOTSTRAP_ADMIN_PASSWORD?请输入初始超管密码：'
export BOOTSTRAP_ADMIN_PASSWORD
BOOTSTRAP_ADMIN_USERNAME=admin cargo run --locked --bin platform-bootstrap
unset BOOTSTRAP_ADMIN_PASSWORD
```

重复执行会核对并返回原有平台租户、根组织和超管标识，不增加账号、不覆盖密码或授权。已有数据与指定初始化账号不匹配时拒绝执行；失败会回滚整笔事务。初始化账号通过认证中心 SSO 登录，平台仍只支持 SSO。

## 重置范围与资源

本机数据重置只处理已确认属于本工作区的数据库、临时资源和旧验证产物。远端库需要明确纳入目标清单后才执行删除。完成后记录库名、表数、业务行数及验证结果，不记录连接串或凭据。

开发验证结束清理本次容器、日志、临时卷、网络、镜像及无用构建缓存。Docker 内部回收与 WSL VHDX 文件压缩分别记录，不能互相替代。


## 权限初始化和发布边界

完成结构及基础数据初始化后，先按[数据权限操作指南](data-grant-user-guide.md)配置公共策略、发布、岗位引用、成员关联与个人收缩，再验证普通成员的真实请求；没有岗位策略时成员即使有功能菜单也可能读到空集合。敏感管理权限仅给平台根内置超管，普通角色不自动升级。

先通过[受限运行角色交接](../ops/identity-deployment/README.md)和verify/readiness，再以平台runtime连接运行API；runtime不得执行DDL、读取users.password_hash或身份私有表。真实SSO issuer、RP、TLS、服务凭据必须由具体部署登记，测试fixture不替代它们。

正式发布前按[候选核验与回退](permission-release.md)核对源码、0001 SHA384、初始化文件和候选SHA256，获取具体环境授权后再操作。不支持原地旧库升级；不能改写checksum、删除迁移账本或把新个人条件降级为更大的旧scope。

### 查询接口权限增量

默认超管岗位覆盖员工、客户的列表与详情四项查询。只支持当前 0001 新库基线和显式初始化，重复初始化保持幂等；不提供旧授权模型迁移、历史 checksum 接管或运行时自动补权。
