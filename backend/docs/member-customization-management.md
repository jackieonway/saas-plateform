# 成员统一个人收缩与有效权限接口

每个组织员工成员拥有一份配置。配置键为稳定 `membershipId`，数据库复合外键验证组织归属；配置与角色或任职没有级联关系。未建立配置头时读取为修订 `0`、两个空集合。功能排除引用 `application_permissions` 的稳定逻辑 ID；重复菜单按应用与权限编码归并为同一个功能。退役功能仍保留原引用，不能把同名条目重新绑定给旧 ID。

管理接口沿用 `MEMBERSHIP_RELATIONS_ENABLED`，默认关闭，显式开启须同时启用 `MEMBERSHIP_LIFECYCLE_ENABLED`；不限制为 test 环境，也不改变当前运行配置。读取需 `system:member-customization:read` 和显式管理范围；非平台根只可读本租户、本组织子树的成员。预览另需 `system:member-customization:write`、实际平台根身份和显式写范围。目标是路径中的具体员工成员，不接受账号 ID 或替代组织字段。

| 方法 | 路径 | 当前行为 |
| --- | --- | --- |
| GET | `/api/memberships/{id}/customizations` | 返回完整配置、统一版本及候选来源状态 |
| POST | `/api/memberships/{id}/customizations/preview` | 验证完整目标，返回结构差量、潜在扩权标记、规范请求及三分钟凭证 |
| PUT | `/api/memberships/{id}/customizations` | 校验身份、版本和预览；重新求值目标成员前后结果并检查恢复委派；审计、修订、回执同事务保存 |
| GET | `/api/memberships/{id}/effective-authorization` | 需独立 read 功能与显式管理读边界，返回精确成员的分应用解释 |
| GET | `/api/permission-operations/{operationId}` | 已提交操作由共享回执机制恢复；重查身份及管理范围 |

完整 PUT（预览需省略 `previewToken`）接收 `expectedVersion`、`operationId`、`reason`、`functionExclusions` 与 `dataRestrictions`。两个集合均必填，各最多 128 条。排除项为 `{applicationId, permissionId}`；数据项为 `{applicationId, resource, action, disabled, retain, exclude}`。`retain`、`exclude` 必须显式为条件对象或 `null`；留空数组会清除对应集合，省略旧条目意味着恢复该项继承。首批数据收缩只接受原生 `system` 应用登记的员工/客户成员 `read` 资源，使用公共策略的受控条件模型，拒绝任职部门条件。限制只描述裁剪，不提供允许来源。

GET 的 `sourceStatus` 是候选公共来源存在性提示，`dormant` 不等价于实际访问结果。来源撤销不改变配置，恢复来源时原限制仍在。预览与提交返回真实 `effectiveImpact.before/after`，采用内部解释合同 `platform-effective-authorization/1`，包含功能决定、来源、硬边界、资源操作的 disabled/retain/exclude、版本和截止时间。恢复继承前后的影响都会展示。版本受当前配置、成员关系及其有效期、发布策略和管理边界约束。操作编号及规范请求与预览绑定；提交结果、修订及审计同事务持久化。401/403/409/503 不得被客户端当作成功结果，响应丢失时先查询原操作结果。

权威求值接入预览和事务复核：目标成员独立查验，不借用操作者会话；恢复的功能须在操作者有效功能内，无法证明收窄的数据变更须覆盖完整显式委派边界，禁止自己解除限制。旧消费者继续使用现有上下文 DTO，仅将完整等价的组织关系投影成唯一 ORG/ORG_SUBTREE grant；不能表达的策略在发布或配置时拒绝，运行时读取失败返回 503。验证复用[成员关联管理 API](member-relation-management.md)文档中的本地专用 PostgreSQL 夹具，过滤 `membership_relation_management::` 可同时运行阶段 3、5、7 的关联回归。


## 成员编辑目录与页面合同

完整配置 GET 额外返回 `catalog`：精确 `tenant`、`organization`（含路径），`counts.departments/positions/roles`（当前有效关系的三个独立 n/8），以及 `applications`、`departments`、`organizationOptions`、`positions`、`policies`。目录沿用本次 CR 管理读边界，不依赖员工业务数据 grant，也不构成授权来源。部门提供完整路径，策略提供当前发布名称；应用标识 `native`、规范功能目录和 `unsupportedReason`。应用目录最多64项，其他选择目录各最多1000项；超限失败，不截断完整配置。

目录纳入统一版本指纹。页面不得把部分应用列表当成配置全集：始终读取并保留完整 `functionExclusions` 与 `dataRestrictions`，只编辑所选应用，提交服务端预览返回的原规范 request。页面读取后核对目标租户、组织和成员，成员唯一编辑器由员工入口及数据权限菜单复用。无来源的原限制显示休眠且不删除。原操作查询需确认目标及成功回执；404、网络或503保持未知结果屏障，不自动重发。
