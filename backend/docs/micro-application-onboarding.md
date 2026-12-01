# qiankun 微应用接入

平台当前只接受 `HTML + TRUSTED`，独立应用使用 `/micro/{code}/*`。宿主以 `loadMicroApp` 手动挂载，由现有路由和授权运行时决定何时启动、更新与卸载。接入前先确认子应用代码可信；qiankun 沙箱不提供独立浏览器进程的隔离。

## 构建契约

新接入交付 HTML 和 classic/UMD JavaScript，公开导出 `bootstrap`、`mount`、`update`、`unmount`。源码可以使用 ESM、TypeScript、React 或 Vue，最终 HTML 不能保留 `script[type=module]`。平台预检和浏览器加载都会拒绝该类入口。当前宿主还保留缺少 `update` 时销毁重挂的兼容处理，新应用应实现四个生命周期以支持原位上下文更新。

qiankun 传参的职责如下：

| 字段 | 使用规则 |
| --- | --- |
| `props.container` | 仅在本次容器内查找挂载点、创建和销毁视图 |
| `props.platform` | MicroProps 2.0：应用 token、用户/租户/组织、菜单权限、路由主题、期限、signal 和回调 |
| `props.services` | 独立宿主能力，如受权限约束的 CSV 下载 |

公共 SDK 为 3.0.0；应用授权上下文和通知协议仍为 1.0。消费者使用自己仓库固定发布物，不运行时读取相邻 SDK 源码。SDK 只协助读取上下文和发送请求，业务后端仍须逐请求授权。

挂载只初始化当前容器；更新处理 token、组织、主题和路由变化；卸载清理请求、定时器、DOM监听与 Socket。请求绑定当前 signal，避免旧上下文响应覆盖新页面。业务请求使用应用 Bearer，凭据不放 URL/持久存储；静态资源请求省略凭据。

## 参考工程

| 编码 | 源工程 | 默认开发入口 |
| --- | --- | --- |
| `work-orders` | 工单 `frontend` | `http://127.0.0.1:3013/index.html` |
| `stores` | 门店 `frontend` | `http://127.0.0.1:3014/index.html` |
| `vue-workshop` | 示例 `micro-vue` | `http://127.0.0.1:3005/index.html` |
| `legacy-jquery` | 示例 `micro-jquery` | `http://127.0.0.1:3006/index.html` |
| `report-center` | 示例 `report-center` | `http://127.0.0.1:3009/index.html` |
| `websocket-chat` | 示例 `websocket` | `http://127.0.0.1:3007/index.html` |

各工程单独启动，平台不自动创建示例应用或授权。宿主旧 `public/sub-apps` Vue/jQuery 副本已删除；示例使用上述独立工程构建的产物。门店历史包保留原字节，本地发布工具只新增并验证 qiankun 版本，不覆盖历史目录，详见[当前初始化与部署](fresh-installation.md)。

## 后台接入流程

1. 在应用管理新建微应用，填写名称与不可变编码。默认生成 `/micro/{code}` 和首页菜单；图标、描述、排序等按需设置。
2. 填写已部署应用的地址，点击“保存并使用”。接入页面自动使用平台 `APPLICATION_ENVIRONMENT`，无需选择开发、预发或生产环境。代理默认开启，在“高级设置”中按需调整；无需填写版本号。
3. 检查入口及页面，完成应用接入。
4. 在租户、组织和角色授权页面统一管理应用及菜单权限，为实际用户分配对应组织角色，使用普通用户验证访问。业务调用另外配置功能权限、独立 APP_RESOURCE 服务凭据和业务 API。

接入面板从 `GET /api/applications/{id}/setup` 获取服务端当前环境，入口配置使用同一环境，与宿主消费环境一致。管理 API 仍保留显式环境参数供运维使用；省略接入检查接口的环境参数时使用 `APPLICATION_ENVIRONMENT`。

## 入口管理

接入页面只维护**直接 URL**：保存完整 HTTP(S) HTML 文件或以 `/` 结尾的目录，origin 先列入服务端 `MICRO_ALLOWED_ORIGINS`；默认开启静态代理。直接配置就绪只证明格式、来源、权限正确，不执行完整 release 资源预检。详见[环境 URL](environment-url-entries.md)。

版本登记、预检、激活与回滚接口仍保留在服务端（`/api/applications/{id}/releases`），供运维脚本与历史版本使用；接入页面不再提供版本登记、ZIP 分发或托管部署入口。历史 iframe/ESM release 只读，不能重新预检、激活或回滚。

版本记录仍可通过 `DELETE /api/applications/{id}/releases/{releaseId}` 删除，需要平台根组织的 `system:application` 权限。当前使用或上一回滚版本、以及存在未完成版本操作时拒绝删除；删除仅移除版本记录和预检结果，不删除部署站点文件。删除与 `DELETE_APPLICATION_RELEASE` 审计在同一事务内完成，等待锁后及提交前复核会话和当前权限，审计失败整体回滚。

## 页面与功能授权

菜单访问是租户、组织、角色三层交集；同一个有效入口菜单必须通过完整链路。菜单与应用授权统一在租户、组织和角色授权页面维护，接入面板不再重复配置。托管 `tenant_admin`、`org_admin` 由平台维护，不作为普通角色手工编辑。

菜单可见不自动赋予业务数据访问。独立后端核对应用身份、功能 permission、组织边界和期限；APP_RESOURCE 私有服务凭据只保存在业务服务端。配置入口不等于所有用户可以使用应用。

| 平台接口 | 用途 |
| --- | --- |
| `GET /api/applications/{id}/setup?environment=...` | 基础入口和菜单检查；追加 tenantId/organizationId/roleId 可核对特定目标 |
| `GET /api/applications/{id}/setup/organizations?tenantId=...` | 最小有效组织候选 |
| `POST /api/applications/{id}/setup/access` | 提交 tenantId、organizationId、roleId、menuIds 追加访问授权 |

基础检查需要平台根组织的 `system:application`。配置目标范围还需 `system:tenant`、`system:authorization`、`system:role`。事务在持锁和提交前复验会话/权限，审计失败回滚。

## 资源与部署验收

资源 publicPath 与业务路由 base 分开：`/micro/{code}` 是用户导航，`/micro-proxy/*` 或版本目录是资源入口。根绝对路径 `/assets/*` 不会自动改写到子应用。图片、字体、动态 chunk 需正确 base 或内联，见[静态代理](environment-url-entries.md#url-微应用静态代理)。

qiankun 的动态脚本执行需要与宿主 CSP 兼容，网关和宿主 Nginx 示例已默认支持可信 HTML 求值，并保持外部来源限制；上线前仍按[部署文档](deployment.md)核对最终响应头。跨域业务 API 的来源是宿主 origin，配置必须显式填写该来源，`Origin:null` 不再是活动接入模式。

至少验证普通用户挂载、同应用路由更新、组织/token替换、撤权、故障重试和卸载。适配器专项不能代替真实宿主、真实子应用与最终网关一起联调。

接入向导仅保留“接入检查”和“应用入口”，不重复选择租户、组织、角色或菜单授权。应用接入与用户授权分别管理；应用、菜单和按钮的使用范围统一在现有租户、组织和角色授权页面配置。旧的 `step=access` 链接回到接入检查，已有授权继续生效。

## 独立业务应用接入与交付

工单和门店拥有各自的前端、Rust API、迁移、平台契约、锁文件和 CI。平台提供身份、菜单、功能权限与 qiankun 宿主，业务仓库自行构建和部署。

仅需接入前端时，从[微应用接入](micro-application-onboarding.md)开始。本文覆盖同时部署业务 API 的交付过程。

### 1. 准备业务和身份

1. 在所属业务仓库安装锁定依赖，运行其检查并构建前后端，记录源提交、构建标识和镜像摘要。
2. 为业务准备专属 PostgreSQL 数据库、运行账号和迁移执行条件。平台 Compose 不创建业务数据库。
3. 为目标业务应用登记独立 APP_RESOURCE 私有服务身份，绑定准确受众与资源动作，将其 ID 和 secret 保存到业务 API 私有环境。外部 OAuth 客户端另外通过身份统一注册簿登记。
4. 登记业务应用与菜单，并核对私有服务登记的应用绑定，核对业务 `backend/manifests` 的菜单、资源动作和平台协议。
5. 为用户当前组织角色配置功能权限，实测读写、组织切换和撤权。

管理工具的 `bootstrap` 只补缺项，不能迁移或覆盖已有应用。所有 ID 使用平台真实 UUID。接口约束见[应用授权契约](application-authorization-contract.md)与[管理 CLI](../tools/platform-admin/README.md)。

### 2. 构建 qiankun 前端

新接入应用使用 `HTML`、`TRUSTED`，宿主导航为 `/micro/<code>`。前端构建须输出包含 `bootstrap`、`mount`、`unmount` 的 qiankun HTML/UMD 产物，SDK 使用所属仓库锁定的 3.0.0 交付。SDK、宿主上下文和业务鉴权分别承担不同责任，接入细节见[微应用接入](micro-application-onboarding.md)。

工单和门店静态 Dockerfile 接收 `APP_CODE`、`APP_VERSION`、`HOST_ORIGIN`、`API_BASE` 等构建参数，取值按各仓库实际构建入口填写。公开配置仅包含版本、准确宿主来源和业务 API 地址。客户端 secret、数据库 URL、平台 session 不进入 HTML、JS、镜像公开层或 URL。

静态站点必须返回正确 MIME，真实文件缺失返回 404，并保留入口所需的完整 JS/CSS/图片/字体。不能用源代码开发服务器或宿主 SPA 回退代替正式产物。

### 3. 选择一种环境入口

| 方式 | 适用情况 | 运维责任 |
| --- | --- | --- |
| 环境 URL + 默认代理 | 每个环境维护一个现行静态站点 | 平台 API 能经允许来源访问上游；网关将 `/micro-proxy/` 原样转给 API |
| 环境 URL + 关闭代理 | 浏览器直连静态站点 | 上游 CORS、宿主 CSP、证书和资源 URL 全部可达 |
| 固定版本 URL | 需要版本登记、预检、激活和回滚 | 保留 `/sub-apps/<code>/versions/<version>/` 的不可变字节和全部旧资源 |

环境 URL 优先于同环境发布指针，更新会改变代理 revision。它不是一次不可变版本发布；恢复到版本指针前需删除该环境 URL 配置并验收实际入口。配置说明见[环境 URL](environment-url-entries.md)。

### 4. 部署 API、网关与授权

业务 `backend/compose.yml` 管理其数据库、API 和静态前端。接入同一受控 edge 网络不会自动生成路由，仍需配置 `/work-orders-api` 或 `/stores-api` 上游。业务 API 的平台 HTTPS 来源、客户端凭据、精确宿主来源和可选 CA 按业务文档设置。

平台 `MICRO_ALLOWED_ORIGINS` 控制服务端抓取静态来源，生产仅使用 HTTPS。宿主 CSP 要满足当前 qiankun 脚本求值要求；仓库网关渲染 JSON 显式设置 `trustedHtmlEval: true`，并核查最终响应。普通业务 API 仍执行自己的身份、成员状态、功能权限和数据范围检查。

### 5. 交付验收

使用真实平台账户完成以下检查并保存证据：

- 首次打开、切换页面、卸载重进和浏览器刷新可用，微应用不会遗留定时器或覆盖宿主路由。
- 列表、详情、创建、修改、成员目录及业务报表遵循当前直接成员和数据范围。
- 切组织、撤权、禁用成员后，前端状态更新且服务端拒绝越权操作。
- JS/CSS MIME 正确、缺资源 404，静态网络请求不携带平台身份凭据。
- 工单额外验证提醒、收件箱及通知授权；未部署通知时按业务行为处理。
- 固定版本切换与回滚后，旧版本 URL 和已打开页面所需资源仍可取回。

升级保留已引用的资源，不修改已执行迁移 SQL/checksum。未知发布或写入结果按原意图查询，不能通过换键、覆盖版本或删目录强行重试。恢复边界见[升级与保留](deployment.md#升级回退与版本保留)及[三库恢复](../ops/recovery/README.md)。
