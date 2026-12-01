# 平台成员和管理边界检查

本文列出现存前端检查入口。测试使用组件/请求替身与源码，不连接业务数据库，也不验证真实 SSO、服务间授权、部署或浏览器端到端。脚本本身以 `frontend/package.json` 和测试源码为准。

## 运行前

在平台 `frontend` 目录安装与执行 Node 所在操作系统匹配的依赖。Windows `node_modules` 含 Windows 版 esbuild，不能直接用 WSL Linux Node 运行；若依赖安装在 Windows，在 Windows 终端使用 `npm.cmd`。需在 WSL 内使用 Linux Node 时，应在独立的 Linux 开发副本安装依赖，避免覆盖其他环境正在使用的目录。

## 前端专项

Windows 终端：

```powershell
npm.cmd run test:employee-relations
npm.cmd run test:management-boundaries
```

在 WSL 的 zsh 中调用已安装的 Windows Node，且当前目录位于 Windows 可访问的工作区时：

```sh
cmd.exe /c npm.cmd run test:employee-relations
cmd.exe /c npm.cmd run test:management-boundaries
```

`test:employee-relations` 关注员工成员关系编辑和成员目录渲染；`test:management-boundaries` 关注账户、角色、组织类型、岗位和成员操作界面边界。两组共享部分测试文件，不能把测试数量直接相加为互不重复的覆盖数。运行前确认 Node、npm 和工作目录；只把本次实际执行结果记为证据。

## 服务端与集成范围

服务端成员管理测试源码见 [membership_relation_management/tests.rs](../src/membership_relation_management/tests.rs)，会话测试见 [sessions_tests.rs](../src/routes/sessions_tests.rs)。数据库依赖、测试数据库创建和清理方式须逐个对照对应测试源码；运行前按工作区规则确认资源归属，不使用已有业务库。原 [权限隔离集成验证](#平台权限隔离集成验证)包含已删除的测试与脚本，保留为历史记录，不得整套照搬。

真实 SSO、受限数据库角色、私有 HTTPS、跨应用授权和实际部署须分别建立当前版本的验证计划和证据；前端专项通过不代表这些项目通过。

## 平台权限隔离集成验证

> **历史验证流程，当前不可直接执行（2026-12-01 核查）**：文中 `phase09_contract_fingerprints.py`、`phase12_cli_acceptance.py`、`query_permissions_acceptance.py` 和前端 `test:permissions:live-browser` 当前缺失；`phase11_browser_live_bridge` 也未在当前成员关系源码中找到。以下命令保留为历史记录，不构成当前版本验证指南或通过证据。当前检查项以现存源码和脚本为准。

本流程只验证平台源码、权威求值和固定消费者合同。不使用业务库、不切换已有预览、不创建容器、不改消费者仓库。浏览器使用真实成员目录组件、真实平台Router、临时PostgreSQL；仅登录完成态和测试身份选择为适配器，不是产品登录入口。

### 环境与资源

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

### 定向后端门禁

在backend目录完成 `cargo test --locked --offline --bin saas-platform-backend --no-run` 后执行：

```sh
cargo test --locked --offline --bin saas-platform-backend   membership_relation_management::tests::phase11:: --   --include-ignored --skip phase11_browser_live_bridge --test-threads=1 --nocapture
cargo test --locked --offline --bin saas-platform-backend   permission_evaluation::tests::phase11_empty_departments_tenant_ceiling_and_platform_tenant_separation --   --exact --test-threads=1
```

不要只用 `phase11` 作为全仓过滤词：其他独立认证/客户门户测试也可能有同名历史编号，需其自己的显式数据库，不能混入本权限测试结果。

关键现有回归可逐个使用完整过滤名执行：`phase03_complete_target_http_matrix`、`phase03_future_capacity_concurrency_and_directory_restore`、`phase03_preview_contract_and_stale_boundaries`、`unsupported_projection_and_customer_never_enter_employee_context`。数据库项需 `--include-ignored --test-threads=1`。不必无理由重复全量默认测试。

### 真实后端浏览器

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

### 固定合同负向检查

- backend执行 `python3 tests/phase09_contract_fingerprints.py`，不生成/覆盖SDK制品。
- 公共SDK目录只读执行下列专项，不修改消费者：

```sh
node --test --test-name-pattern="archived and unknown|authorization identity|unchanged metadata" tests/client.test.mjs
```

仅认可旧ORG/ORG_SUBTREE的完整等价投影；未知条件、版本、字段、混合scope和不支持的retain/exclude拒绝，不扩大降级。租户通用首批白名单为空，不能把内核资格检查说成存在实际业务HTTP端点。

### 结束清理

通过finally或shell退出trap保证成功/失败都清理。先确认本轮库余量为0；异常留下的库只可在已核验的本轮集群内按精确名称删除。停止本轮pg_ctl，确认ROOT的绝对路径仍位于 `/tmp/rust-saas-phase03-phase11.*` 后删除集群目录及日志。删除本轮manifest、done标记、专属链接临时目录和临时日志；保留源码、构建缓存、正式截图和报告。不碰已安装PostgreSQL或其他任务目录。

最后检查Docker占用与下游仓库Git状态，记录实际结果。新库安装和发布候选属于独立任务，本流程不部署。


### 空库安装与受限runtime专项

在同一规则创建的 `/tmp/rust-saas-phase03-phase12.<随机后缀>` 专属集群上，额外导出 `PHASE12_OWNED_PG` 为本轮集群绝对目录，再执行：

```sh
cargo test --locked --offline --bin saas-platform-backend membership_relation_management::tests::phase12::phase12_fresh_bootstrap_restricted_runtime_complete_permission_chain -- --exact --ignored --nocapture --test-threads=1
```

用例从空库迁移、调用当前bootstrap、核对幂等/665923地区/敏感权限，执行实际create-roles/provision/verify，再让真实Router连接平台受限runtime；账号/目录及已登录证明为显式fixture，成员分配用实际管理API。测试普通成员列表在功能权限与组织边界约束下返回正确结果，并检查普通角色不能管理平台设置。远端身份fixture不是运行角色对身份私表的访问权限。

先构建Linux release二进制，再在backend目录使用本轮显式环境执行实际CLI检查：

```sh
cargo build --release --locked --offline --bin saas-platform-backend --bin platform-bootstrap --bin platform-migrate
python3 tests/phase12_cli_acceptance.py --bootstrap target/release/platform-bootstrap
```

CLI脚本只接受已核验的phase12 socket集群；它为实际命令构造含显式用户名、host和库名的完整DATABASE_URL（测试维护变量的短socket URL不适合作为CLI URL），创建独立命名新库，使用临时随机fixture密码；真实bootstrap连续两次执行，检查密码不重置、SQLx SHA384等于当前0001、没有创建RP或会话，finally删除本项测试库。它不连接已安装PostgreSQL或业务库。所有验证结束后仍须清理本轮专属集群与临时日志。

### 平台旧权限模型清理回归

在 backend 目录执行 `cargo test --locked --offline --bin saas-platform-backend --no-run`，将输出的测试二进制绝对路径传给 `python3 tests/query_permissions_acceptance.py <测试二进制>`。脚本只使用本次创建的 Unix socket PostgreSQL 18 集群：验证当前 0001 基线、重复初始化、旧权限表不存在、只读结构指纹和恢复 typed 清单；再执行管理员、应用管理、计数、通知、新模型资源投影、列表与详情独立权限以及旧入口 404 回归。finally 停止并删除集群和临时日志，不使用 Docker。

恢复纯组件检查使用安装了项目 `ops/identity-recovery/requirements.txt` 依赖的 Python 执行 `python3 -m unittest discover -s ops/identity-recovery -p 'test_*.py'`。此检查与真实灾难恢复、SSO 和部署验收分开记录。

## 平台权限候选核验、正式发布与回退

> 历史方案：以下材料涉及已移除的数据权限机制及缺失脚本，只供追溯；当前发布以现行源码、部署文档和本次验证为准。

本指南不授权操作现有环境。候选可构建、隔离验证与正式部署是三个不同事实。当前仅支持全新安装的唯一0001，不做旧UUID/旧checksum/旧成员授权迁移。

### 候选组成与校验

候选应包含当前实际工作树源码快照（包括未提交修改与新增文件、反映删除）、Linux发布二进制 `saas-platform-backend`、`platform-bootstrap`、`platform-migrate`、前端dist及SHA256清单。额外记录唯一0001的SHA384、初始化SQL、Cargo/package锁文件、当前SDK固定wire指纹和支持集合。不要只对Git HEAD打包后声称含未提交实现。

源码包排除 `.git`、依赖/构建缓存、真实 `.env`/凭据、开发临时产物；示例配置保留。清单只描述候选，不含会话、密码或预览凭证。候选文件不应直接写入在线服务目录。重建后校验二进制/静态文件摘要；编译器、目标平台和profile改变时重新验证，不能把摘要相同与权限规则正确混为一谈。

历史打包脚本 `tests/phase12_package_candidate.py` 当前缺失，不能按旧流程生成候选。正式发布前须先建立并验证当前版本的候选打包、清单和摘要流程；当前文档不提供替代脚本。

### 实际发布步骤（需另获环境授权）

1. 指定本机/远端、环境、库名、维护窗口、责任人与恢复点；确认不是旧库原地接管。备份或创建独立新库必须有该任务授权。
2. 验证候选manifest及当前0001/初始化/配置一致；以管理连接执行 `platform-bootstrap`（或明确单独migrate后bootstrap）。密码经受保护进程环境输入，不写入报告。
3. 登记真实固定HTTPS issuer、员工RP/callback、TLS/CA、各用途独立服务凭据；按create-roles/provision/verify完成受限runtime交接并检查readiness。fixture身份不是生产SSO登记。
4. 显式设置生命周期/成员管理开关。普通角色不自动新增敏感权限。
5. 用普通成员验证实际列表/详情/菜单、关闭与恢复、越界拒绝、版本、到期和审计；验证外部旧输出只含完整等价scope。验证失败保持旧环境不切换或停止该新实例，不扩大授权。
6. 单独批准后切换具体环境，监控401/403/409/503、权限版本与审计；新环境通过后再按明确授权处理旧资源。不能把测试通过当作已经发布。

### 支持集合与硬边界

角色功能并集、组织硬边界和成员disabled状态统一求值；无功能来源拒绝。首批原生system员工/客户成员read，条件以catalog登记为准；不虚构客户员工部门或业务写动作。平台通用只允许实际平台根且仍须有功能；租户通用仅同租户实际唯一根，首批白名单为空。每成员部门/任职/角色各8，半开区间与并发检查不截断。

context1.0、SDK3.0.0、MicroProps2.0固定wire不变。门店、工单、门户和认证产品流程不在本候选改造范围。

### 安全回退

- 切换前失败：不启用候选；只删除本任务隔离资源，不能擅自清理原业务库。
- 切换后异常：按已批准恢复点恢复相互匹配的应用、配置和数据库；恢复后重新证明权限版本、普通成员拒绝和审计。旧二进制若不理解当前schema，不允许仅降级二进制继续服务。
- 不修改SQLx checksum，不删除迁移历史来接管旧库；不把关闭管理开关解释为回退运行授权。
- 暂停管理入口或撤销已知问题来源可作为止损，但仍由新权威内核拒绝；权威不可用时保持503/拒绝，不继续使用旧大权限。此类配置变更同样需要版本、预览、委派和审计。

回退是否可执行取决于具体环境备份、业务数据和批准窗口，本指南不声称已经在现有业务环境演练或执行。
