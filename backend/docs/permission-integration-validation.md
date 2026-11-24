# 平台权限隔离集成验证

本流程只验证平台源码、权威求值和固定消费者合同。不使用业务库、不切换已有预览、不创建容器、不改消费者仓库。浏览器使用真实成员目录与个人收缩组件、真实平台Router、临时PostgreSQL；仅登录完成态和测试身份选择为适配器，不是产品登录入口。

## 环境与资源

- WSL2、当前仓库Rust工具链、PostgreSQL17+（含btree_gist）、Windows Node与Chrome。
- 前端先按其README安装依赖并执行 `npm run build`。
- 每轮仅创建一个任务自有Unix socket集群，使用 `/tmp/rust-saas-phase03-phase11.<随机后缀>/data`；所有重试复用该集群，单项测试自行建删 `permissions_phase03_*` 新库。
- 启动前确认 `docker context show` 和 `docker system df`；本流程不调用Docker，不使用共享PostgreSQL服务。

按本机PostgreSQL版本选择bin目录，`initdb -D "$ROOT/data" -A trust --no-locale -E UTF8` 后，将 `listen_addresses=''`、`unix_socket_directories='$ROOT/socket'` 和 `max_connections=40` 写入该集群配置；只允许Unix socket。`ROOT` 必须先由 `mktemp -d /tmp/rust-saas-phase03-phase11.XXXXXXXX` 创建，socket目录放在其下。使用 `pg_ctl -D "$ROOT/data" -l "$ROOT/postgres.log" -w start` 启动。

```sh
# 仅指向上面本轮创建的ROOT；不要填写业务URL。
export PERMISSIONS_PHASE03_TEST_DATABASE_URL="postgresql:///postgres?host=$ROOT/socket"
export PERMISSIONS_PHASE03_TEST_CLUSTER_ID="$(psql "$PERMISSIONS_PHASE03_TEST_DATABASE_URL" -Atc 'SELECT system_identifier FROM pg_control_system()')"
```

测试还会核验system_identifier、data_directory、维护库名和Unix socket；缺少显式环境时失败，不回退到 `.env`。

## 定向后端门禁

在backend目录完成 `cargo test --locked --offline --bin saas-platform-backend --no-run` 后执行：

```sh
cargo test --locked --offline --bin saas-platform-backend   membership_relation_management::tests::phase11:: --   --include-ignored --skip phase11_browser_live_bridge --test-threads=1 --nocapture
cargo test --locked --offline --bin saas-platform-backend   permission_evaluation::tests::phase11_empty_departments_tenant_ceiling_and_platform_tenant_separation --   --exact --test-threads=1
```

不要只用 `phase11` 作为全仓过滤词：其他独立认证/客户门户测试也可能有同名历史编号，需其自己的显式数据库，不能混入本权限测试结果。

关键现有回归可逐个使用完整过滤名执行：`phase03_complete_target_http_matrix`、`phase03_future_capacity_concurrency_and_directory_restore`、`phase03_preview_contract_and_stale_boundaries`、`phase05_policy_lifecycle_immutability_scopes_audit_and_recovery`、`phase09_preview_restore_delegation_audit_and_replay`、`permission_evaluation::tests::`、`phase09_resource_adapter_projects_canonical_sources_and_capabilities`、`unsupported_projection_and_customer_never_enter_employee_context`、`data_policies::model::tests::`。数据库项需 `--include-ignored --test-threads=1`。不必无理由重复全量默认测试。

## 真实后端浏览器

本轮仅运行一个bridge；启动前确认 `/tmp/phase11-live-bridge.json`、`/tmp/phase11-live-browser.done` 不存在。不要打印manifest中的测试会话证明。

WSL终端（沿用同一自有数据库环境）：

```sh
umask 077
PHASE11_LIVE_BROWSER=1 cargo test --locked --offline --bin saas-platform-backend   membership_relation_management::tests::phase11::phase11_browser_live_bridge --   --exact --ignored --nocapture --test-threads=1
```

确认manifest已生成后，在Windows终端的frontend目录执行：

```powershell
npm run test:permissions:live-browser
```

Windows须能通过本机localhost转发访问WSL测试监听端口。Node测试代理仅将本轮fixture证明附加到测试请求，不向浏览器或日志暴露证明；没有替换API响应、求值或数据库。页面从真实 `/api/auth/permissions` 读取权限。桥接程序最多等待240秒；浏览器结束写PASS/FAIL，后端核对两次成功写入的真实审计。Chrome进程和临时profile由finally清理。

此流程覆盖普通员工基线、管理员disabled后甲为空/乙不变、同账号子组织403、恢复后甲重新可见。若失败，保留错误摘要再清理本轮资源；不把按钮禁用或表格空白本身当成授权证据。

## 固定合同负向检查

- backend执行 `python3 tests/phase09_contract_fingerprints.py`，不生成/覆盖SDK制品。
- 公共SDK目录只读执行下列专项，不修改消费者：

```sh
node --test --test-name-pattern="archived and unknown|authorization identity|unchanged metadata" tests/client.test.mjs
```

仅认可旧ORG/ORG_SUBTREE的完整等价投影；未知条件、版本、字段、混合scope和不支持的retain/exclude拒绝，不扩大降级。租户通用首批白名单为空，不能把内核资格检查说成存在实际业务HTTP端点。

## 结束清理

通过finally或shell退出trap保证成功/失败都清理。先确认本轮库余量为0；异常留下的库只可在已核验的本轮集群内按精确名称删除。停止本轮pg_ctl，确认ROOT的绝对路径仍位于 `/tmp/rust-saas-phase03-phase11.*` 后删除集群目录及日志。删除本轮manifest、done标记、专属链接临时目录和临时日志；保留源码、构建缓存、正式截图和报告。不碰已安装PostgreSQL或其他任务目录。

最后检查Docker占用与下游仓库Git状态，记录实际结果。新库安装和发布候选属于独立任务，本流程不部署。


## 空库安装与受限runtime专项

在同一规则创建的 `/tmp/rust-saas-phase03-phase12.<随机后缀>` 专属集群上，额外导出 `PHASE12_OWNED_PG` 为本轮集群绝对目录，再执行：

```sh
cargo test --locked --offline --bin saas-platform-backend membership_relation_management::tests::phase12::phase12_fresh_bootstrap_restricted_runtime_complete_permission_chain -- --exact --ignored --nocapture --test-threads=1
```

用例从空库迁移、调用当前bootstrap、核对幂等/665923地区/敏感权限，执行实际create-roles/provision/verify，再让真实Router连接平台受限runtime；账号/目录及已登录证明为显式fixture，策略发布、岗位关联、成员分配和个人收缩均用实际管理API。测试普通成员在无来源、已关联策略、disabled后分别读取0、2、0条，并检查普通角色不能管理平台设置或个人收缩。远端身份fixture不是运行角色对身份私表的访问权限。

先构建Linux release二进制，再在backend目录使用本轮显式环境执行实际CLI检查：

```sh
cargo build --release --locked --offline --bin saas-platform-backend --bin platform-bootstrap --bin platform-migrate
python3 tests/phase12_cli_acceptance.py --bootstrap target/release/platform-bootstrap
```

CLI脚本只接受已核验的phase12 socket集群；它为实际命令构造含显式用户名、host和库名的完整DATABASE_URL（测试维护变量的短socket URL不适合作为CLI URL），创建独立命名新库，使用临时随机fixture密码；真实bootstrap连续两次执行，检查密码不重置、SQLx SHA384等于当前0001、没有创建RP或会话，finally删除本项测试库。它不连接已安装PostgreSQL或业务库。所有验证结束后仍须清理本轮专属集群与临时日志。

## 平台旧权限模型清理回归

在 backend 目录执行 `cargo test --locked --offline --bin saas-platform-backend --no-run`，将输出的测试二进制绝对路径传给 `python3 tests/query_permissions_acceptance.py <测试二进制>`。脚本只使用本次创建的 Unix socket PostgreSQL 18 集群：验证当前 0001 基线、重复初始化、旧权限表不存在、只读结构指纹和恢复 typed 清单；再执行管理员、应用管理、计数、通知、新模型资源投影、列表与详情独立权限以及旧入口 404 回归。finally 停止并删除集群和临时日志，不使用 Docker。

恢复纯组件检查使用安装了项目 `ops/identity-recovery/requirements.txt` 依赖的 Python 执行 `python3 -m unittest discover -s ops/identity-recovery -p 'test_*.py'`。此检查与真实灾难恢复、SSO 和部署验收分开记录。
