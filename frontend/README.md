# SaaS 平台前端

员工管理提供多部门、多任职及成员角色配置；成员能力中的 `employeeRelations.enabled`、读取权限及 GET 返回的 `canManage` 分别控制入口、可读和可写。平台运行授权已接入成员关系与个人收缩的权威求值；管理开关默认关闭，显式开启还须启用成员生命周期，不自动切换已有预览环境。专项检查为 `npm run test:employee-relations`，相关回归为 `npm run test:management-boundaries`；合同见[成员关联管理 API](../backend/docs/member-relation-management.md)。

“个人收缩 / 有效权限”按具体租户、组织和成员打开唯一编辑器；数据权限菜单的成员查询复用该编辑器。功能勾选表示排除，个人数据仅支持 disabled、retain、exclude，不增加公共来源。三个 n/8 独立展示；有效结果解释包含角色、任职部门路径、发布策略版本和硬边界。固定消费者不支持的数据条件不开放编辑。

编辑前完整读取所有应用，预览和 PUT 使用同一完整目标集合；空数组清空、遗漏旧项恢复继承，恢复可能扩权并由服务端复核委派。换应用清理未保存草稿，身份代际变更隔离旧响应。结果未知保留原 operationId 并冻结写入，404 不等于未执行。专项：`npm run test:member-customizations`；Windows Chrome 浏览器流程：先 `npm run build`，再 `npm run test:member-customizations:browser`。浏览器使用真实页面、构建 CSS 和隔离 HTTP 夹具，只证明界面及请求行为；服务端边界由独立真实数据库测试验证。

本目录是平台的 React 19、TypeScript、Vite 6 宿主，可以独立安装、检查、构建和制作静态镜像。独立微应用的运行入口为 `/micro/:appCode/*`，统一使用 qiankun 2.10.16 加载 HTML，并通过已固定的微应用 SDK 3.0.0 接收平台授权上下文。

业务身份切换开始时，宿主同步撤销旧请求、通知连接和微应用的 lifetime，并向其他标签页广播会话 ID、版本、切换状态和每次独立生成的128位随机关联值。其他标签页立即冻结；同一旧版本的会话读取不能提前恢复它，只有完整匹配原切换三元组的结束提示才允许重新证明原来源，服务端确认的新会话／新版本也可触发更新。新标签页初始化、别的会话或同会话同版本的旧切换消息都不能代替当前切换结束。切换提交后先卸载旧实例，再用新应用能力和上下文挂载；旧 SDK 回调和迟到响应不能写入或覆盖新组织。

完整身份跳转把原切换三元组放进受控返回路径的单个 `__platform_context_switch` 查询参数，宿主初始化严格检查格式／长度并立即从 URL 移除。该标记仅用于关联，不是凭据或权限，不进入业务缓存；恢复仍须服务端 Cookie 会话、来源和上下文证明。取消或明确拒绝后只恢复仍有效的原来源，不从本地缓存恢复凭据。请求超时、5xx 或未知结果保持原屏障，不能靠又一次旧 GET 或迟到提示自动解冻；须等权威的新会话／版本，或用户通过完整页面导航重新登录。当前切换 POST 也不能被其他标签页提示中断。账号、具体成员、成员类型或身份／账号版本改变均会销毁旧状态，客户门户的会话不能进入员工宿主。

并行切换分别记录，结算一项不能清除另一项；待定集合最多32项，超限保持暂停，不淘汰尚未结算的操作；已结算关联值最多记忆128项，淘汰后最多导致额外暂停。不同版本逐项比较：仍有同会话 r2 切换待定时，r2 的 GET 不能因为另一项 r1 已失效而恢复。所有远端协调操作在恢复后、发送前统一检查屏障，覆盖已排队续期、直接成员选择、切换和登出；本页纯内存清理不宣告远端切换已完成。

SDK 3.0.0、MicroProps 2.0、上下文 1.0 与通知 1.0 保持现行协议；`phase` 和 `switchId` 仅用于宿主标签页协调。当前浏览器入口仅列出实际存在的测试文件，真实后端验证按下述隔离流程运行。

真实后端普通员工闭环使用 `npm run test:permissions:live-browser`，须先按[隔离集成验证指南](../backend/docs/permission-integration-validation.md)启动本轮专属桥接测试。它不同于个人收缩HTTP夹具：权限、成员列表、配置写入和审计均由真实平台后端与任务自有PostgreSQL产生；登录完成态仍为显式测试适配器。

## 运行边界

| 页面类型 | 当前实现 | 入口 |
| --- | --- | --- |
| 平台控制台、Athena、Hermes 等内置页面 | 宿主 React 路由，按页面懒加载 | `/system/*`、`/athena/*`、`/hermes/*` 等 |
| 独立微应用 | qiankun HTML 入口、可信运行模式 | `/micro/:appCode/*` |
| 菜单外链 | `SELF` 使用 `/embed` 中的 iframe，其他方式在新窗口打开 | 已授权菜单的精确 HTTP/HTTPS URL |

因此，“独立微应用加载统一为 qiankun”不代表控制台所有页面都已拆成微应用，也不代表外链嵌入功能已经移除。qiankun 使用自己的 JavaScript 沙箱和实验性样式隔离；子应用仍在宿主页面内执行，必须按可信代码管理。

OAuth 客户端页使用身份服务的统一注册簿，按应用、环境、运行方式、人员/机器及账号/业务上下文筛选，并配置资源范围与凭据。创建和轮换结果只在当前操作中显示；提交结果未知时查询原 operation，避免重复创建或再次轮换。平台仅管理统一注册簿，不提供 OAuth 签发、设备授权或旧客户端管理页面。公开协议示例使用[独立 OIDC RP 与机器 CLI](../../saas-examples/oidc-rp/README.md)。

员工和客户页面默认按具体成员关系展示姓名、账号、电话和组织，启停与删除只作用于该成员关系。员工部门岗位、角色与数据授权各有独立入口；客户页面不提供员工维护。具有相应独立权限的平台根管理员可进入“账号安全管理”标签维护全局资料、状态、退役和密码，页面明确这些操作影响全部身份。新建及账号变更遇到未知结果时保留原操作并阻止重复提交，按原编号恢复；密码只保存在本次页面内存。当前成员及操作恢复回归入口为 `npm run test:management-boundaries`。

员工与客户入口分别使用 `system:user`、`system:customer`，维护动作另需 `system:user:write`、`system:customer:write`；角色分配、全局账号维护和重置密码分别使用独立权限。平台根管理员获得对应账号能力后，成员页会展示“管理账号安全”快捷入口。若已有当前基线数据库尚未登记这些权限，按[后端菜单同步命令](../backend/README.md)更新内置目录与平台超管授权，再刷新页面；普通组织和角色仍需按授权范围显式配置。

“组织机构 → 岗位管理”按组织维护岗位，提供新增、编辑、启停和删除。员工新增及“部门岗位”中的岗位统一使用选择控件；切换员工所属组织会清空原部门与岗位，重新加载该组织可分配的目录。下级组织只能查询自身及下级，部门、岗位和成员关系缓存按登录身份隔离。停用岗位保留原分配，但不再接受新分配；有员工使用的岗位不可删除。

客户端登出配置使用 `logoutMode`、`backchannelLogoutUri` 和 `backchannelTargetId`。新客户端先使用 `SHORT_SESSION_ONLINE_CHECK`；部署责任人核验该客户端的具体接收目标后，才可编辑为 `BACK_CHANNEL`。第三方地址还须与当前环境独立审核的同域精确 HTTPS 地址一致。填写 UUID 不会建立核验事实，目标缺失、过期或不匹配时服务端拒绝启用；纯停用或退役保留这三项配置。合作方申请只提交待审核地址，不管理 owner 核验目标。字段与后端边界见[Phase 20 合同](../backend/docs/designs/unified-auth/phase-20-logout-delivery-contract.md)。隔离 HTTP 浏览器夹具只证明表单和请求行为，不能作为实际 owner 核验或投递成功的证据。

当前客户端管理页面提供客户端登记、应用认证配置、编辑、凭据轮换、撤销和退役。合作方申请审核与账号邀请尚未作为当前页面入口接入，不作为现版本已交付能力；相关历史设计不能替代当前路由和实际验收。

接入面板把认证中心账号安全管理和平台重新验证分开：账号安全页负责 TOTP 绑定与管理；“重新验证平台登录”只接受当前同源的 `/auth/step-up?return=/system/oauth/clients` 受控入口，确认草稿丢失后开始新的平台登录会话。首次未绑定 TOTP 时先重新验证主认证，再在账号安全页绑定并验证；如平台会话仍缺近期认证，再通过受控入口重新验证。刷新页面不会把另一条 SSO 会话的认证状态移入当前平台会话。

公共 `DialogContent` 与 `AlertDialogContent` 默认限制在动态视口高度内并允许纵向滚动，覆盖各页面的长表单与确认弹窗；已有定制布局可继续显式覆盖滚动策略。OAuth 编辑框采用固定标题/操作栏与独立滚动表单，小窗口下始终能访问取消和保存。避免在具体页面重复创建无高度上限的固定弹窗。

Vue、jQuery 等正式示例源码位于同工作区独立的 `saas-examples` 仓库。宿主不再保存 `public/sub-apps` 示例副本，也不提供 `/sub-apps/<app>/index.html` 非版本别名；开发代理和正式登记入口分别按下文配置。宿主默认构建不会替独立仓库构建产物。架构与验收入口见[项目文档](../backend/docs/README.md)。

## 开发环境

仓库 `.nvmrc` 固定 Node 24.22.1，`package.json` 要求 Node `>=24.22.1 <25`、npm `>=11.16.0 <12`，并通过 `.npmrc` 开启引擎检查。先确认当前终端实际使用的版本：

```powershell
node --version
npm --version
npm ci --ignore-scripts --no-audit --no-fund
```

依赖通过 `package-lock.json` 固定。使用[平台开发指南](../backend/docs/development.md)启动 Rust 后端后，在本目录执行：

```powershell
npm run dev
```

访问 `http://127.0.0.1:3000`。开发服务严格占用 3000 端口，端口冲突会失败。`npm run preview` 只预览构建结果，不提供下面的开发代理，不能替代联调入口。

### 开发代理

`vite.config.ts` 只配置转发，不启动任何后端或业务前端。启动 Vite 前可以用环境变量覆盖目标：

```powershell
$env:BACKEND_PROXY_TARGET = 'http://127.0.0.1:3001'
npm run dev
```

| 浏览器路径 | 默认目标 | 环境变量 |
| --- | --- | --- |
| `/api`、`/auth`、`/micro-proxy` | `http://127.0.0.1:3001` | `BACKEND_PROXY_TARGET` |
| `/work-orders-api` | `http://127.0.0.1:3004` | `WORK_ORDERS_DEV_PROXY_TARGET` |
| `/stores-api` | `http://127.0.0.1:3031` | `STORES_DEV_PROXY_TARGET` |
| `/sub/vue` | `http://127.0.0.1:3005` | `MICRO_VUE_DEV_PROXY_TARGET` |
| `/sub/jquery` | `http://127.0.0.1:3006` | `MICRO_JQUERY_DEV_PROXY_TARGET` |
| `/socket.io`，含 WebSocket Upgrade | `http://127.0.0.1:3003` | `NOTIFICATION_DEV_PROXY_TARGET` |

地图请求有独立公网代理并剥离平台凭据。外部访问 Vite 时，`DEV_ALLOWED_HOSTS` 接受逗号分隔的精确主机名，不接受 URL、端口或通配符。

版本静态文件从 `../deploy/micro-apps/<appCode>/versions/<version>/` 提供，也可以通过绝对路径 `MICRO_APPS_DEV_DIR` 指定存储目录。缺失目录不会阻止 Vite 启动；缺失文件和非法路径返回真实 404。生产环境由网关和 Rust 服务处理微应用资源，见[部署指南](../backend/docs/deployment.md)。

## 微应用加载与授权

实现集中在 `src/components/micro/`：

1. `MicroAppContainer.tsx` 从当前用户 profile 的已授权应用中发现应用，等待所选应用与路由一致；普通用户不需要读取应用管理接口。
2. 宿主向 `/api/apps/session-token` 申请应用受众令牌，再向 `/api/apps/:appCode/context` 获取完整上下文。可执行入口以该实时上下文为准。
3. `entry.ts` 仅接受 `entryType=HTML`、`runtimeMode=TRUSTED`；旧入口显示重新配置提示。加载每个异步阶段都重新检查入口、授权和取消信号。
4. `qiankun.ts` 使用 `loadMicroApp` 和标准生命周期。子应用从 qiankun props 的 `platform` 获取严格的 MicroProps DTO，从 `services` 获取宿主能力，从 `container` 获取本次挂载节点。
5. 授权变化走子应用可选 `update`；没有 `update` 时串行卸载并重新挂载。切换组织、离开页面、授权失效和到期会撤销旧 signal，迟到结果不能进入新上下文。

MicroProps 使用活动 SDK `3.0.0`、契约 `2.0`，包括应用令牌、用户、租户、组织、组织范围、角色、权限、数据授权、菜单、上下文版本/序号、到期时间、路由、主题及通知/导航回调。`routePath` 完整保留 React Router 的 pathname、search、hash；只变化 query 或 hash 也会更新子应用。菜单授权仍单独按 pathname 归一化判断，query/hash 内容不能授予其他路径访问权。

新应用交付 HTML 与经典脚本/UMD，按平台接入合同导出 qiankun `bootstrap`、`mount`、`update`、`unmount` 四个生命周期；运行时仍为缺少 `update` 的既有应用保留上文所述重挂回退。`script[type=module]` 会被明确拒绝。资源加载禁用预取，剥离 Authorization/Cookie 并使用 `credentials: omit`；业务 API 必须通过应用令牌和 SDK 客户端访问。`services.downloadCsv` 另行检查有效上下文、导出权限、数据授权、文件名、大小和频率。

`runtime.ts` 对同页可信生命周期串行编排，单阶段默认期限 10 秒。生命周期超时或无法证明成功卸载时，页面运行域被锁定，必须刷新整个宿主页面恢复；取消信号和超时不能终止已经执行的 JavaScript。

接入时可按环境配置直接 URL，默认启用平台同域代理；也可以登记版本、检查资源并激活部署。直接 URL 覆盖该环境的版本入口，移除后恢复已激活版本。旧应用重新配置时保持停用，待代码适配完成再启用。菜单、租户、组织、角色授权仍是独立前提，保存入口并不代表用户已有访问权。完整步骤见[微应用接入](../backend/docs/micro-application-onboarding.md)。

## 检查与构建

组织类型、授权候选、成员动作和账号结果恢复的聚焦回归使用 `npm run test:management-boundaries`。默认 `npm test` 运行当前全部本地单元与静态交付测试，并检查所有脚本引用文件存在、默认清单无遗漏；共享组件夹具已恢复。

在本目录执行与 CI 前端任务相同的入口：

```powershell
npm run sdk:check
npm run qiankun:check
npm run lint
npm run typecheck
npm test
npm run build
```

`sdk:check` 校验 `vendor/micro-app-sdk/SOURCE.json`、发行 manifest、文件集合、长度和 SHA-256，拒绝本地漂移。升级 SDK 应在 SDK 仓库生成并交付完整发行物，不能手改 vendor 文件通过检查。跨端 Rust DTO 一致性由仓库 `.github/tests/sdk-consumer-contract.mjs` 检查。

`qiankun:check` 检查活动源码、public 和当前 SDK，拒绝旧微应用桥接、SDK 1 与宿主内置微应用副本。`build` 在生成 dist 后自动对产物再次检查。HTML 通过固定开发依赖 parse5 解析真实 script 元素及属性实体，避免注释和脚本字符串干扰；解码后的 type 按浏览器规则精确匹配 module，不做空白归一化。宿主自己的 Vite ESM 入口合法，子应用 HTML 不允许 module 脚本；独立 SDK 历史 releases 不属于活动交付扫描范围。

`npm test` 覆盖当前本地 Node 契约、成员/策略组件与静态交付测试；浏览器集成须显式执行。失效测试别名已移除，默认门禁不启动浏览器或数据库。`build` 先执行 TypeScript 构建检查，再生成 dist 并核验 qiankun 交付。单元通过不代表真实 SSO 或部署通过。

## 目录导航

| 路径 | 用途 |
| --- | --- |
| `src/api/` | 平台 HTTP API 和 DTO |
| `src/components/micro/` | qiankun、授权快照和宿主服务 |
| `src/components/layout/` | 应用选择、菜单、权限守卫和宿主布局 |
| `src/pages/` | 宿主页面及应用接入/发布管理 |
| `vendor/micro-app-sdk/` | 已固定、可校验的 SDK 发行物 |
| `tests/` | 契约、组件和浏览器场景 |
| `deploy/` | 静态镜像、缓存策略和历史资源工具 |

生产镜像使用本目录作为构建上下文，由非特权 Nginx 在 8080 提供宿主静态文件，健康路径为 `/healthz`。镜像构建、网关分工和旧 hash 资源保留见[静态交付](deploy/README.md)；CI 实际门禁见[持续集成说明](../.github/README.md)。

## 数据权限候选管理

「数据权限」维护公共策略草稿、发布、启停及历史引用；「岗位管理 → 数据权限」维护同组织岗位的策略关联。条件来自服务端资源目录，发布和关联都要先审阅预览。策略已接入平台权威求值，个人操作限制按服务端资源目录编辑；通知发布仅提供已登记的组织条件。新建组织条件默认包含下级，显式本级仍可用于收窄。参见[公共策略接口](../backend/docs/data-policy-management.md)，专项检查为 `npm run test:data-policies`。
