# 成员与访问控制

账号由身份服务拥有；租户、组织、成员与授权由平台拥有。一个成员用独立 UUIDv7 标识，绑定账号、组织与 `EMPLOYEE` 或 `CUSTOMER` 类型；数据库从首次初始化即使用三元唯一键。

控制台只接受当前有效员工成员。员工控制台的 `/api/auth/profile` 在数据库查询时只读取 `EMPLOYEE` 成员，不返回客户身份及其专属组织；停用员工仍可返回不可选原因。BFF 的员工身份列表也只查询有效员工。客户门户只接受登记 RP 允许且当前有效的客户成员。此过滤不改变 SSO 账号认证、其他 RP 的应用访问，也不收窄成员管理接口对客户成员的管理能力；客户端不能通过组织 ID 推断、补建或扩大成员身份。

会话证明绑定 user、tenant、organization、membership、memberType、identityVersion、accountVersion 和原始认证来源。账号或成员代际变化、组织停用、来源 RP 策略变化、会话撤销和上下文切换都会使旧证明失效。

平台功能先对当前成员有效角色取并集，再与租户许可、组织完整祖先链和应用上限相交并减去该成员功能排除。数据按resource/action逐任职绑定后取岗位公共并集，与组织硬边界及retain相交再扣exclude，disabled优先拒绝。对外旧scope只能是完整等价投影。前端过滤用于交互，服务端每次请求重新检查权威版本与最早截止。

员工与客户分别使用 `system:user`、`system:customer` 读取权限，对应成员维护使用 `system:user:write`、`system:customer:write`。成员启停只作用于具体成员关系。角色分配另需 `system:role:assign` 与可委派角色校验；全局账号资料、启停及删除需要平台根上下文和 `system:account:write`，密码重置另需 `system:account:reset-password`。完整组织矩阵、上限管理及候选接口见[组织层级与授权委派](organization-and-delegation.md)。

成员写入与客户能力的显式开关按实际部署配置，不再依赖旧阶段 rollout receipt。并发修改遵循账号、应用/来源、成员和会话的既定锁顺序；事务提交前复核原始证明，不用新代际修补旧请求。

客户端用途由当前登记约束，人员授权与机器 `client_credentials` 分开。人员登录仅在 SSO 完成，平台没有 password grant 或本地登录 ticket。

统一客户端管理记录的 `id` 是 UUIDv7 内部键，用于管理路由、组成员和凭据操作；`clientId` 是身份服务登记的公开 OAuth 标识，按原值显示和复制，可与内部键不同。平台接受身份当前合同规定的 1–100 个 Unicode 字符且不含控制字符的公开标识，不执行 UUID 解析、裁剪或大小写转换。同一分页列表可以同时包含默认 UUID 标识、独立标准 RP 和 MACHINE 标识；任何不符合合同的响应行仍使整页失败关闭，不跳过该行或扩大管理权限。
