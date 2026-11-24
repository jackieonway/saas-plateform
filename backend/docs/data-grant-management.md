# 数据授权配置与旧接口退役边界

当前不再使用直接成员 `membership_data_grants` 作为在线授权来源。旧 `GET/PATCH /api/data-grants`、`GET /api/data-grants/options`、`POST /api/data-grants/preview` 已删除路由；不能把旧差量请求作为当前完整PUT。旧授权表和补权路径已从当前新库基线及生产代码删除。

## 当前管理合同

- [公共策略与岗位引用](data-policy-management.md)：草稿/发布/启停、完整岗位policyIds、受控目录与统一预览。
- [成员关联](member-relation-management.md)：精确成员部门、任职、角色完整集合，三类各8。
- [成员个人收缩和解释](member-customization-management.md)：完整functionExclusions/dataRestrictions，只裁剪，不增加来源。
- [实际操作指南](data-grant-user-guide.md)：当前页面、步骤、未知结果及兼容边界。

接口目录独立后，`applications[]` 还可配置 `catalogMaintainers` 与 `catalogVerifiers`，分别授权应用凭证维护本应用目录和提交核验结果；未配置时只有平台根管理员可维护。

`DATA_GRANT_POLICY` 名称保留为受控资源能力与管理范围配置，不表示恢复直接成员授权。两个顶层数组 `applications`、`managementScopes` 必填；外部应用capabilities按实际资源/动作/scopes登记，memberLookups和organizationLookups另行登记，不能靠发现目录获得写权限。managementScopes含精确tenantId、organizationId、includeDescendants、read/write；未知字段、重复对象及非法UUID拒绝。未配置为拒绝。

初始工程上限为4MiB配置、64应用、每应用128个capability/目录用途及128管理边界。管理功能、平台根、角色委派和数据边界在服务端复核，按钮可见性不构成授权证据。范围配置变化需按具体环境发布流程重启相关平台进程，不能自动切换现有预览。

外部固定wire及独立调用方继续遵守[应用授权契约](application-authorization-contract.md)、[组织目录合同](application-organization-directory.md)。不能完整等价表达的策略拒绝，不回退到旧的较大scope。
