# 平台 API

Rust/Axum 平台 API。账号认证由独立身份服务提供，平台拥有租户、组织、成员、授权、应用、发布、审计与通知业务。

[管理员设备与会话](docs/admin-sessions.md)说明平台会话查询、设备撤销、认证中心全账号吊销及操作恢复。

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

当前基线包含多部门、多任职、成员角色、发布策略与成员持续收缩；平台运行时已统一读取新关系与权威求值，不叠加旧 user_roles 或直接成员 grant。结构见[成员关系存储](docs/member-relation-storage.md)，完整GET/PUT、预览与原操作恢复见[成员关联管理 API](docs/member-relation-management.md)。管理开关默认关闭，开启还须启用成员生命周期；关闭管理开关不会恢复旧授权读取。

## 开发与检查

公共策略提供草稿、不可变发布、启停、岗位关联和预览/原操作恢复，运行时仅使用已发布且有效的公共来源。管理员从「数据权限」配置策略，在岗位关联，再从精确成员配置部门、任职、角色及个人收缩。操作步骤见[数据权限使用指南](docs/data-grant-user-guide.md)，内部合同与消费者限制见[公共策略管理](docs/data-policy-management.md)。

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked
```

默认 API 监听 3001。SSO/BFF 配置缺失时启动失败，旧平台密码登录、ticket 和公开平台 refresh 不存在。数据库集成测试必须使用显式的任务自有 PostgreSQL；具体命令和环境变量见各测试模块。

## 工程导航

- [当前文档](docs/README.md)、[架构](docs/architecture.md)、[部署](docs/deployment.md)
- [SSO](docs/sso-only.md)、[身份角色交接](ops/identity-deployment/README.md)
- [应用授权](docs/application-authorization-contract.md)、[微应用接入](docs/micro-application-onboarding.md)
- [管理 CLI](tools/platform-admin/README.md)、[网关](nginx/README.md)、[运维](ops/README.md)

工单、门店、客户门户和通知服务独立部署，构建本项目不读取相邻仓库的业务实现。SDK 固定发布物按其自己的完整性合同校验。
