# 平台 API

Rust/Axum 平台 API。账号认证由独立身份服务提供，平台拥有租户、组织、成员、授权、应用、发布、审计与通知业务。

[管理员设备与会话](docs/sso-only.md#管理员设备与会话)说明平台会话查询、设备撤销、认证中心全账号吊销及操作恢复。

## 架构与数据归属

管理宿主经 HTTPS 网关访问平台 API，微应用使用 qiankun 和固定版本 SDK。身份服务负责账号密码、全局 SSO、统一 OAuth/OIDC、客户端登记和认证审计；平台负责租户、组织、具体成员、角色菜单、应用授权、管理会话、发布及通知。客户门户使用独立 CUSTOMER OIDC BFF，工单和门店分别保存业务数据，通知服务负责实时传输。

平台与身份服务共享物理 PostgreSQL 数据库，通过独立 owner、受限运行角色和窄函数隔离认证与业务授权：身份服务不能读取平台角色菜单或修改管理员政策，平台 runtime 不能读取密码哈希或直接修改认证状态。平台逐请求在线核验身份，上游不可用时失败关闭。

工单、门店和客户门户分别使用独立数据库，通过认证后的平台 HTTP 合同核对应用 token、成员、组织边界和资源动作授权，不依赖平台内部 Rust crate，也不直查共享账号表。内部账号、成员、登记记录、会话及业务对象使用 UUIDv7，公开 subject 与 RP sid 为不透明标识。

平台登录采用 SSO code + PKCE，服务端校验 state、nonce 和 issuer，使用 HttpOnly Cookie 并明确选择员工成员；成员、账号和策略代际与原始来源绑定。客户门户使用独立 RP、Cookie 和成员选择空间。应用发布支持当前环境 URL 和不可变版本，导航、资源地址和后端代理路由分别校验；菜单展示不能替代后端授权。

## 数据库与启动

当前唯一结构基线为 `migrations/0001_init.sql`，目标为 PostgreSQL 17+ 的空数据库。应用生成 UUIDv7；SQLx 历史和 checksum 必须匹配，不能接管旧库或重写历史。

在本目录设置明确的 `DATABASE_URL` 后执行：

```sh
cargo run --locked --bin platform-migrate
```

该命令只初始化结构，不启动服务、不导入行、不创建用户或演示业务数据。独立身份部署由管理作业完成初始化与 owner/ACL 交接；平台 runtime 设置 `IDENTITY_REMOTE_ENABLED=true`，只做 readiness，不代为迁移和 seed。

[全新安装](docs/fresh-installation.md)说明四个库的边界和初始化顺序。初次安装可执行 `cargo run --locked --bin platform-bootstrap` 一次完成当前结构及平台基础数据初始化：创建一个平台租户、根组织和超管，补齐员工身份、角色及基础菜单授权。`DATABASE_URL`、`BOOTSTRAP_ADMIN_PASSWORD` 必须明确提供，用户名 `BOOTSTRAP_ADMIN_USERNAME` 默认 `admin`；重复执行保留原有账号和密码。[开发指南](docs/development.md)说明 SSO、RP、TLS、配置和运行命令。

已有当前基线数据库出现员工/客户菜单权限与源码不一致时，使用数据库管理连接显式设置 `DATABASE_URL` 后执行 `cargo run --locked --bin platform-sync-menus`。该命令校正员工/客户入口及独立操作按钮、删除已撤下的镜像部署/ZIP 分发按钮，并补齐平台根内置超管授权；重复执行幂等。普通角色和子组织的新增权限仍在授权页面配置，具体规则见[组织层级与授权委派](docs/organization-and-delegation.md)。

当前 `0001` 同时建立组织级 `positions` 岗位目录。“组织机构 → 岗位管理”使用 `system:position` 权限，员工新增及部门岗位通过已启用岗位选择分配，服务端验证岗位归属；目录同步命令也可补齐当前基线中的岗位菜单。增加岗位表后，旧预览库需按全新安装流程建立新库，不能改写已有 SQLx checksum。

当前基线包含多部门、多任职与成员角色；平台使用功能权限和组织边界，不再提供数据权限策略。结构见[成员关系存储](docs/member-relation-management.md#成员关系存储)，完整GET/PUT、预览与原操作恢复见[成员关联管理 API](docs/member-relation-management.md)。管理开关默认关闭，开启还须启用成员生命周期；关闭管理开关不会恢复旧授权读取。

## 开发与检查

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked
```

默认 API 监听 3001。SSO/BFF 配置缺失时启动失败，旧平台密码登录、ticket 和公开平台 refresh 不存在。数据库集成测试必须使用显式的任务自有 PostgreSQL；具体命令和环境变量见各测试模块。

## 工程导航

- [当前文档](docs/README.md)、[架构](#架构与数据归属)、[部署](docs/deployment.md)
- [SSO](docs/sso-only.md)、[身份角色交接](ops/identity-deployment/README.md)
- [应用授权](docs/application-authorization-contract.md)、[微应用接入](docs/micro-application-onboarding.md)
- [管理 CLI](tools/platform-admin/README.md)、[网关](nginx/README.md)、[运维](docs/README.md#运维工具)

工单、门店、客户门户和通知服务独立部署，构建本项目不读取相邻仓库的业务实现。SDK 固定发布物按其自己的完整性合同校验。
