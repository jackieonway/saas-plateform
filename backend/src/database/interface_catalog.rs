//! 平台原生接口声明与同步。只维护 NATIVE 来源，不触碰手工或第三方记录。
use serde_json::json;
use uuid::Uuid;
mod metadata;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncResult {
    pub declared: usize,
}

#[derive(Clone, Debug)]
struct NativeDeclaration {
    operation_code: String,
    variant_key: String,
    name: String,
    remarks: String,
    method: String,
    route: String,
}

fn native_declarations() -> Vec<NativeDeclaration> {
    NATIVE_API_DECLARATIONS
        .iter()
        .map(|(operation_code, variant_key, _name, endpoint)| {
            let (method, route) = endpoint.split_once(' ').expect("native endpoint");
            let (name, remarks) = metadata::description(operation_code);
            NativeDeclaration {
                operation_code: (*operation_code).to_owned(),
                variant_key: (*variant_key).to_owned(),
                name: name.to_owned(),
                remarks: remarks.to_owned(),
                method: method.to_owned(),
                route: route.to_owned(),
            }
        })
        .collect::<Vec<_>>()
}

/// 平台自身路由的后台声明。启动同步只处理 NATIVE 来源，不覆盖手工资料和管理端选择。
pub const NATIVE_API_DECLARATIONS: &[(&str, &str, &str, &str)] = &[
    (
        "native-session-admin-user-list",
        "default",
        "管理员会话用户列表",
        "GET /api/admin/session-users",
    ),
    (
        "native-post-api-admin-session-users-id-revoke-all",
        "default",
        "POST /api/admin/session-users/{id}/revoke-all",
        "POST /api/admin/session-users/{id}/revoke-all",
    ),
    (
        "native-session-admin-list",
        "default",
        "管理员会话列表",
        "GET /api/admin/sessions",
    ),
    (
        "native-post-api-admin-sessions-id-revoke",
        "default",
        "POST /api/admin/sessions/{id}/revoke",
        "POST /api/admin/sessions/{id}/revoke",
    ),
    (
        "native-application-list",
        "default",
        "应用列表",
        "GET /api/applications",
    ),
    (
        "native-application-create",
        "default",
        "新增应用",
        "POST /api/applications",
    ),
    (
        "native-application-delete",
        "default",
        "删除应用",
        "DELETE /api/applications/{id}",
    ),
    (
        "native-application-detail",
        "default",
        "应用详情",
        "GET /api/applications/{id}",
    ),
    (
        "native-application-update",
        "default",
        "维护应用",
        "PUT /api/applications/{id}",
    ),
    (
        "native-application-access-policy-read",
        "default",
        "读取应用访问策略",
        "GET /api/applications/{id}/access-policy",
    ),
    (
        "native-application-access-policy-write",
        "default",
        "维护应用访问策略",
        "PUT /api/applications/{id}/access-policy",
    ),
    (
        "native-application-deployments",
        "default",
        "应用部署列表",
        "GET /api/applications/{id}/deployments",
    ),
    (
        "native-post-api-applications-id-deployments-environment-rollback",
        "default",
        "POST /api/applications/{id}/deployments/{environment}/rollback",
        "POST /api/applications/{id}/deployments/{environment}/rollback",
    ),
    (
        "native-application-releases",
        "default",
        "应用版本列表",
        "GET /api/applications/{id}/releases",
    ),
    (
        "native-post-api-applications-id-releases",
        "default",
        "POST /api/applications/{id}/releases",
        "POST /api/applications/{id}/releases",
    ),
    (
        "native-application-release-retention-preview",
        "default",
        "版本保留预览",
        "GET /api/applications/{id}/releases/retention-preview",
    ),
    (
        "native-application-release-storage",
        "default",
        "应用版本存储信息",
        "GET /api/applications/{id}/releases/storage",
    ),
    (
        "native-post-api-applications-id-releases-upload",
        "default",
        "POST /api/applications/{id}/releases/upload",
        "POST /api/applications/{id}/releases/upload",
    ),
    (
        "native-application-release-delete",
        "default",
        "删除应用版本",
        "DELETE /api/applications/{id}/releases/{release_id}",
    ),
    (
        "native-post-api-applications-id-releases-release-id-activate",
        "default",
        "POST /api/applications/{id}/releases/{release_id}/activate",
        "POST /api/applications/{id}/releases/{release_id}/activate",
    ),
    (
        "native-post-api-applications-id-releases-release-id-preflight",
        "default",
        "POST /api/applications/{id}/releases/{release_id}/preflight",
        "POST /api/applications/{id}/releases/{release_id}/preflight",
    ),
    (
        "native-application-setup",
        "default",
        "读取应用接入配置",
        "GET /api/applications/{id}/setup",
    ),
    (
        "native-post-api-applications-id-setup-access",
        "default",
        "POST /api/applications/{id}/setup/access",
        "POST /api/applications/{id}/setup/access",
    ),
    (
        "native-application-setup-organizations",
        "default",
        "应用接入组织列表",
        "GET /api/applications/{id}/setup/organizations",
    ),
    (
        "native-application-url-entry-delete",
        "default",
        "删除应用入口",
        "DELETE /api/applications/{id}/url-entry",
    ),
    (
        "native-application-url-entry-read",
        "default",
        "读取应用入口",
        "GET /api/applications/{id}/url-entry",
    ),
    (
        "native-application-url-entry-write",
        "default",
        "维护应用入口",
        "PUT /api/applications/{id}/url-entry",
    ),
    (
        "native-post-api-apps-session-token",
        "default",
        "POST /api/apps/session-token",
        "POST /api/apps/session-token",
    ),
    (
        "native-post-api-apps-appcode-authorize",
        "default",
        "POST /api/apps/{appCode}/authorize",
        "POST /api/apps/{appCode}/authorize",
    ),
    (
        "native-get-api-apps-appcode-context",
        "default",
        "GET /api/apps/{appCode}/context",
        "GET /api/apps/{appCode}/context",
    ),
    (
        "native-get-api-apps-appcode-members",
        "default",
        "GET /api/apps/{appCode}/members",
        "GET /api/apps/{appCode}/members",
    ),
    (
        "native-get-api-apps-appcode-members-userid",
        "default",
        "GET /api/apps/{appCode}/members/{userId}",
        "GET /api/apps/{appCode}/members/{userId}",
    ),
    (
        "native-post-api-apps-appcode-notifications",
        "default",
        "POST /api/apps/{appCode}/notifications",
        "POST /api/apps/{appCode}/notifications",
    ),
    (
        "native-get-api-apps-appcode-organizations",
        "default",
        "GET /api/apps/{appCode}/organizations",
        "GET /api/apps/{appCode}/organizations",
    ),
    (
        "native-get-api-apps-appcode-organizations-organizationid",
        "default",
        "GET /api/apps/{appCode}/organizations/{organizationId}",
        "GET /api/apps/{appCode}/organizations/{organizationId}",
    ),
    (
        "native-post-api-apps-appcode-runtime-events",
        "default",
        "POST /api/apps/{appCode}/runtime-events",
        "POST /api/apps/{appCode}/runtime-events",
    ),
    (
        "native-authorization-audit",
        "default",
        "查询授权审计日志",
        "GET /api/audit-logs",
    ),
    (
        "native-authorization-audit-export",
        "default",
        "导出授权审计日志",
        "GET /api/audit-logs/export",
    ),
    (
        "native-auth-login-history",
        "default",
        "登录历史",
        "GET /api/auth/login-history",
    ),
    (
        "native-get-api-auth-menus",
        "default",
        "GET /api/auth/menus",
        "GET /api/auth/menus",
    ),
    (
        "native-auth-my-sessions",
        "default",
        "本人会话列表",
        "GET /api/auth/my-sessions",
    ),
    (
        "native-auth-password-update",
        "default",
        "修改密码",
        "PUT /api/auth/password",
    ),
    (
        "native-get-api-auth-permissions",
        "default",
        "GET /api/auth/permissions",
        "GET /api/auth/permissions",
    ),
    (
        "native-get-api-auth-profile",
        "default",
        "GET /api/auth/profile",
        "GET /api/auth/profile",
    ),
    (
        "native-delete-api-auth-sessions-id",
        "default",
        "DELETE /api/auth/sessions/{id}",
        "DELETE /api/auth/sessions/{id}",
    ),
    (
        "native-department-create",
        "default",
        "新增部门",
        "POST /api/departments",
    ),
    (
        "native-get-api-departments-organizations",
        "default",
        "GET /api/departments/organizations",
        "GET /api/departments/organizations",
    ),
    (
        "native-get-api-departments-tree",
        "default",
        "GET /api/departments/tree",
        "GET /api/departments/tree",
    ),
    (
        "native-department-delete",
        "default",
        "删除部门",
        "DELETE /api/departments/{id}",
    ),
    (
        "native-department-update",
        "default",
        "维护部门",
        "PUT /api/departments/{id}",
    ),
    (
        "native-get-api-external-menus",
        "default",
        "GET /api/external/menus",
        "GET /api/external/menus",
    ),
    (
        "native-get-api-external-roles",
        "default",
        "GET /api/external/roles",
        "GET /api/external/roles",
    ),
    (
        "native-get-api-health",
        "default",
        "GET /api/health",
        "GET /api/health",
    ),
    (
        "native-get-api-health-live",
        "default",
        "GET /api/health/live",
        "GET /api/health/live",
    ),
    (
        "native-get-api-identity-applications-operations-id",
        "default",
        "GET /api/identity/applications/operations/{id}",
        "GET /api/identity/applications/operations/{id}",
    ),
    (
        "native-get-api-identity-applications-id-projection",
        "default",
        "GET /api/identity/applications/{id}/projection",
        "GET /api/identity/applications/{id}/projection",
    ),
    (
        "native-put-api-identity-applications-id-projection",
        "default",
        "PUT /api/identity/applications/{id}/projection",
        "PUT /api/identity/applications/{id}/projection",
    ),
    (
        "native-get-api-identity-client-operations-id",
        "default",
        "GET /api/identity/client-operations/{id}",
        "GET /api/identity/client-operations/{id}",
    ),
    (
        "native-get-api-identity-clients",
        "default",
        "GET /api/identity/clients",
        "GET /api/identity/clients",
    ),
    (
        "native-post-api-identity-clients",
        "default",
        "POST /api/identity/clients",
        "POST /api/identity/clients",
    ),
    (
        "native-get-api-identity-clients-id",
        "default",
        "GET /api/identity/clients/{id}",
        "GET /api/identity/clients/{id}",
    ),
    (
        "native-patch-api-identity-clients-id",
        "default",
        "PATCH /api/identity/clients/{id}",
        "PATCH /api/identity/clients/{id}",
    ),
    (
        "native-post-api-identity-clients-id-credentials",
        "default",
        "POST /api/identity/clients/{id}/credentials",
        "POST /api/identity/clients/{id}/credentials",
    ),
    (
        "native-post-api-identity-clients-id-credentials-revoke",
        "default",
        "POST /api/identity/clients/{id}/credentials/revoke",
        "POST /api/identity/clients/{id}/credentials/revoke",
    ),
    (
        "native-interface-catalog-update",
        "default",
        "编辑接口",
        "PUT /api/interface-catalog/operations/{id}",
    ),
    (
        "native-interface-catalog-remove",
        "default",
        "删除接口",
        "DELETE /api/interface-catalog/operations/{id}",
    ),
    (
        "native-interface-catalog-list",
        "default",
        "接口目录列表",
        "GET /api/interface-catalog",
    ),
    (
        "native-interface-catalog-integration",
        "default",
        "查看接口接入状态",
        "GET /api/interface-catalog/operations/{id}/integration",
    ),
    (
        "native-interface-catalog-register",
        "default",
        "登记接口操作",
        "POST /api/interface-catalog/registrations",
    ),
    (
        "native-interface-catalog-tree",
        "default",
        "接口目录权限树",
        "GET /api/interface-catalog/tree",
    ),
    (
        "native-get-api-internal-metrics",
        "default",
        "GET /api/internal/metrics",
        "GET /api/internal/metrics",
    ),
    (
        "native-get-api-internal-notifications-context-proof",
        "default",
        "GET /api/internal/notifications/context-proof",
        "GET /api/internal/notifications/context-proof",
    ),
    (
        "native-get-api-maps-ip-location",
        "default",
        "GET /api/maps/ip-location",
        "GET /api/maps/ip-location",
    ),
    (
        "native-get-api-maps-reverse",
        "default",
        "GET /api/maps/reverse",
        "GET /api/maps/reverse",
    ),
    (
        "native-get-api-maps-search",
        "default",
        "GET /api/maps/search",
        "GET /api/maps/search",
    ),
    (
        "native-get-api-maps-tiles-z-x-file",
        "default",
        "GET /api/maps/tiles/{z}/{x}/{file}",
        "GET /api/maps/tiles/{z}/{x}/{file}",
    ),
    (
        "native-post-api-memberships",
        "default",
        "POST /api/memberships",
        "POST /api/memberships",
    ),
    (
        "native-get-api-memberships-capabilities",
        "default",
        "GET /api/memberships/capabilities",
        "GET /api/memberships/capabilities",
    ),
    (
        "native-delete-api-memberships-id",
        "default",
        "DELETE /api/memberships/{id}",
        "DELETE /api/memberships/{id}",
    ),
    (
        "native-get-api-memberships-id-departments",
        "default",
        "GET /api/memberships/{id}/departments",
        "GET /api/memberships/{id}/departments",
    ),
    (
        "native-put-api-memberships-id-departments",
        "default",
        "PUT /api/memberships/{id}/departments",
        "PUT /api/memberships/{id}/departments",
    ),
    (
        "native-get-api-memberships-id-position-assignments",
        "default",
        "GET /api/memberships/{id}/position-assignments",
        "GET /api/memberships/{id}/position-assignments",
    ),
    (
        "native-put-api-memberships-id-position-assignments",
        "default",
        "PUT /api/memberships/{id}/position-assignments",
        "PUT /api/memberships/{id}/position-assignments",
    ),
    (
        "native-post-api-memberships-id-replace-identity",
        "default",
        "POST /api/memberships/{id}/replace-identity",
        "POST /api/memberships/{id}/replace-identity",
    ),
    (
        "native-get-api-memberships-id-roles",
        "default",
        "GET /api/memberships/{id}/roles",
        "GET /api/memberships/{id}/roles",
    ),
    (
        "native-put-api-memberships-id-roles",
        "default",
        "PUT /api/memberships/{id}/roles",
        "PUT /api/memberships/{id}/roles",
    ),
    (
        "native-post-api-memberships-id-second-identity",
        "default",
        "POST /api/memberships/{id}/second-identity",
        "POST /api/memberships/{id}/second-identity",
    ),
    (
        "native-put-api-memberships-id-status",
        "default",
        "PUT /api/memberships/{id}/status",
        "PUT /api/memberships/{id}/status",
    ),
    (
        "native-menu-create",
        "default",
        "新增菜单",
        "POST /api/menus",
    ),
    (
        "native-menu-tree",
        "default",
        "菜单权限树",
        "GET /api/menus/tree",
    ),
    (
        "native-menu-delete",
        "default",
        "删除菜单",
        "DELETE /api/menus/{id}",
    ),
    (
        "native-menu-update",
        "default",
        "维护菜单",
        "PUT /api/menus/{id}",
    ),
    (
        "native-get-api-monitor-overview",
        "default",
        "GET /api/monitor/overview",
        "GET /api/monitor/overview",
    ),
    (
        "native-get-api-monitor-system",
        "default",
        "GET /api/monitor/system",
        "GET /api/monitor/system",
    ),
    (
        "native-get-api-monitor-tenant-insights",
        "default",
        "GET /api/monitor/tenant-insights",
        "GET /api/monitor/tenant-insights",
    ),
    (
        "native-get-api-monitor-tenant-insights-export",
        "default",
        "GET /api/monitor/tenant-insights/export",
        "GET /api/monitor/tenant-insights/export",
    ),
    (
        "native-delete-api-notifications",
        "default",
        "DELETE /api/notifications",
        "DELETE /api/notifications",
    ),
    (
        "native-notification-list",
        "default",
        "通知列表",
        "GET /api/notifications",
    ),
    (
        "native-notification-create",
        "default",
        "创建通知",
        "POST /api/notifications",
    ),
    (
        "native-notification-prefs",
        "default",
        "通知偏好",
        "GET /api/notifications/prefs",
    ),
    (
        "native-put-api-notifications-prefs",
        "default",
        "PUT /api/notifications/prefs",
        "PUT /api/notifications/prefs",
    ),
    (
        "native-put-api-notifications-read-all",
        "default",
        "PUT /api/notifications/read-all",
        "PUT /api/notifications/read-all",
    ),
    (
        "native-put-api-notifications-read-batch",
        "default",
        "PUT /api/notifications/read-batch",
        "PUT /api/notifications/read-batch",
    ),
    (
        "native-get-api-notifications-socket-context",
        "default",
        "GET /api/notifications/socket-context",
        "GET /api/notifications/socket-context",
    ),
    (
        "native-get-api-notifications-unread-count",
        "default",
        "GET /api/notifications/unread-count",
        "GET /api/notifications/unread-count",
    ),
    (
        "native-notification-delete",
        "default",
        "删除通知",
        "DELETE /api/notifications/{id}",
    ),
    (
        "native-get-api-notifications-id",
        "default",
        "GET /api/notifications/{id}",
        "GET /api/notifications/{id}",
    ),
    (
        "native-put-api-notifications-id-read",
        "default",
        "PUT /api/notifications/{id}/read",
        "PUT /api/notifications/{id}/read",
    ),
    (
        "native-organization-create",
        "default",
        "新增组织",
        "POST /api/organizations",
    ),
    (
        "native-get-api-organizations-account-operations-operationid",
        "default",
        "GET /api/organizations/account-operations/{operationId}",
        "GET /api/organizations/account-operations/{operationId}",
    ),
    (
        "native-post-api-organizations-account-operations-operationid",
        "default",
        "POST /api/organizations/account-operations/{operationId}",
        "POST /api/organizations/account-operations/{operationId}",
    ),
    (
        "native-organization-management-tree",
        "management",
        "组织管理目录",
        "GET /api/organizations/tree",
    ),
    (
        "native-organization-delete",
        "default",
        "删除组织",
        "DELETE /api/organizations/{id}",
    ),
    (
        "native-organization-update",
        "default",
        "维护组织",
        "PUT /api/organizations/{id}",
    ),
    (
        "native-get-api-organizations-id-authorizations",
        "default",
        "GET /api/organizations/{id}/authorizations",
        "GET /api/organizations/{id}/authorizations",
    ),
    (
        "native-organization-authorizations",
        "default",
        "维护组织授权",
        "PUT /api/organizations/{id}/authorizations",
    ),
    (
        "native-get-api-organizations-id-deletion-preview",
        "default",
        "GET /api/organizations/{id}/deletion-preview",
        "GET /api/organizations/{id}/deletion-preview",
    ),
    (
        "native-post-api-organizations-id-initialize-administrator",
        "default",
        "POST /api/organizations/{id}/initialize-administrator",
        "POST /api/organizations/{id}/initialize-administrator",
    ),
    (
        "native-organization-status",
        "default",
        "维护组织状态",
        "PUT /api/organizations/{id}/status",
    ),
    (
        "native-get-api-permission-operations-id",
        "default",
        "GET /api/permission-operations/{id}",
        "GET /api/permission-operations/{id}",
    ),
    (
        "native-get-api-permission-options",
        "default",
        "GET /api/permission-options",
        "GET /api/permission-options",
    ),
    (
        "native-post-api-permission-previews",
        "default",
        "POST /api/permission-previews",
        "POST /api/permission-previews",
    ),
    (
        "native-get-api-platform-branding",
        "default",
        "GET /api/platform/branding",
        "GET /api/platform/branding",
    ),
    (
        "native-platform-settings-read",
        "default",
        "读取平台设置",
        "GET /api/platform/settings",
    ),
    (
        "native-platform-settings-write",
        "default",
        "维护平台设置",
        "PUT /api/platform/settings",
    ),
    (
        "native-position-list",
        "default",
        "岗位列表",
        "GET /api/positions",
    ),
    (
        "native-position-create",
        "default",
        "新增岗位",
        "POST /api/positions",
    ),
    (
        "native-get-api-positions-organizations",
        "default",
        "GET /api/positions/organizations",
        "GET /api/positions/organizations",
    ),
    (
        "native-position-delete",
        "default",
        "删除岗位",
        "DELETE /api/positions/{id}",
    ),
    (
        "native-position-update",
        "default",
        "维护岗位",
        "PUT /api/positions/{id}",
    ),
    (
        "native-region-list",
        "default",
        "地区列表",
        "GET /api/regions",
    ),
    (
        "native-region-create",
        "default",
        "新增地区",
        "POST /api/regions",
    ),
    (
        "native-get-api-regions-options",
        "default",
        "GET /api/regions/options",
        "GET /api/regions/options",
    ),
    (
        "native-get-api-regions-resolve",
        "default",
        "GET /api/regions/resolve",
        "GET /api/regions/resolve",
    ),
    (
        "native-get-api-regions-versions",
        "default",
        "GET /api/regions/versions",
        "GET /api/regions/versions",
    ),
    (
        "native-post-api-regions-versions",
        "default",
        "POST /api/regions/versions",
        "POST /api/regions/versions",
    ),
    (
        "native-delete-api-regions-versions-version",
        "default",
        "DELETE /api/regions/versions/{version}",
        "DELETE /api/regions/versions/{version}",
    ),
    (
        "native-region-delete",
        "default",
        "删除地区",
        "DELETE /api/regions/{id}",
    ),
    (
        "native-region-update",
        "default",
        "维护地区",
        "PUT /api/regions/{id}",
    ),
    ("native-role-list", "default", "角色列表", "GET /api/roles"),
    (
        "native-role-create",
        "default",
        "新增角色",
        "POST /api/roles",
    ),
    (
        "native-role-delete",
        "default",
        "删除角色",
        "DELETE /api/roles/{id}",
    ),
    (
        "native-role-update",
        "default",
        "维护角色",
        "PUT /api/roles/{id}",
    ),
    (
        "native-get-api-roles-id-menu-options",
        "default",
        "GET /api/roles/{id}/menu-options",
        "GET /api/roles/{id}/menu-options",
    ),
    (
        "native-get-api-roles-id-menus",
        "default",
        "GET /api/roles/{id}/menus",
        "GET /api/roles/{id}/menus",
    ),
    (
        "native-role-menu-assign",
        "default",
        "维护角色菜单",
        "PUT /api/roles/{id}/menus",
    ),
    ("native-search", "default", "全局搜索", "GET /api/search"),
    (
        "native-tenant-list",
        "default",
        "租户列表",
        "GET /api/tenants",
    ),
    (
        "native-tenant-create",
        "default",
        "新增租户",
        "POST /api/tenants",
    ),
    (
        "native-get-api-tenants-account-operations-operationid",
        "default",
        "GET /api/tenants/account-operations/{operationId}",
        "GET /api/tenants/account-operations/{operationId}",
    ),
    (
        "native-tenant-account-operation-status",
        "default",
        "读取租户账号操作结果",
        "POST /api/tenants/account-operations/{operationId}",
    ),
    (
        "native-get-api-tenants-options",
        "default",
        "GET /api/tenants/options",
        "GET /api/tenants/options",
    ),
    (
        "native-tenant-delete",
        "default",
        "删除租户",
        "DELETE /api/tenants/{id}",
    ),
    (
        "native-tenant-update",
        "default",
        "维护租户",
        "PUT /api/tenants/{id}",
    ),
    (
        "native-get-api-tenants-id-authorizations",
        "default",
        "GET /api/tenants/{id}/authorizations",
        "GET /api/tenants/{id}/authorizations",
    ),
    (
        "native-tenant-authorizations",
        "default",
        "维护租户授权",
        "PUT /api/tenants/{id}/authorizations",
    ),
    (
        "native-tenant-initialize-administrator",
        "default",
        "初始化租户管理员",
        "POST /api/tenants/{id}/initialize-administrator",
    ),
    (
        "native-tenant-status",
        "default",
        "维护租户状态",
        "PUT /api/tenants/{id}/status",
    ),
    ("native-user-list", "employee", "员工列表", "GET /api/users"),
    (
        "native-customer-user-list",
        "customer",
        "客户账号列表",
        "GET /api/users",
    ),
    (
        "native-user-create",
        "employee",
        "新增员工",
        "POST /api/users",
    ),
    (
        "native-user-account-operation-status",
        "employee",
        "读取员工账号操作结果",
        "GET /api/users/account-operations/{id}",
    ),
    (
        "native-user-account-operation-recover",
        "employee",
        "恢复员工账号操作",
        "POST /api/users/account-operations/{id}",
    ),
    (
        "native-user-batch-status",
        "employee",
        "批量维护员工状态",
        "POST /api/users/batch-status",
    ),
    (
        "native-user-delete",
        "employee",
        "删除员工",
        "DELETE /api/users/{id}",
    ),
    (
        "native-user-update",
        "employee",
        "维护员工",
        "PUT /api/users/{id}",
    ),
    (
        "native-user-reset-password",
        "employee",
        "重置员工密码",
        "POST /api/users/{id}/reset-password",
    ),
    (
        "native-user-status",
        "employee",
        "维护员工状态",
        "PUT /api/users/{id}/status",
    ),
    (
        "native-post-auth-backchannel-logout",
        "default",
        "POST /auth/backchannel-logout",
        "POST /auth/backchannel-logout",
    ),
    (
        "native-get-auth-callback",
        "default",
        "GET /auth/callback",
        "GET /auth/callback",
    ),
    (
        "native-get-auth-config",
        "default",
        "GET /auth/config",
        "GET /auth/config",
    ),
    (
        "native-post-auth-context-switch",
        "default",
        "POST /auth/context-switch",
        "POST /auth/context-switch",
    ),
    (
        "native-post-auth-context-token",
        "default",
        "POST /auth/context-token",
        "POST /auth/context-token",
    ),
    (
        "native-get-auth-login",
        "default",
        "GET /auth/login",
        "GET /auth/login",
    ),
    (
        "native-post-auth-logout",
        "default",
        "POST /auth/logout",
        "POST /auth/logout",
    ),
    (
        "native-get-auth-session",
        "default",
        "GET /auth/session",
        "GET /auth/session",
    ),
    (
        "native-get-auth-step-up",
        "default",
        "GET /auth/step-up",
        "GET /auth/step-up",
    ),
    (
        "native-get-micro-proxy-app-code-revision",
        "default",
        "GET /micro-proxy/{app_code}/{revision}",
        "GET /micro-proxy/{app_code}/{revision}",
    ),
    (
        "native-get-micro-proxy-app-code-revision-x",
        "default",
        "GET /micro-proxy/{app_code}/{revision}/",
        "GET /micro-proxy/{app_code}/{revision}/",
    ),
    (
        "native-get-micro-proxy-app-code-revision-path",
        "default",
        "GET /micro-proxy/{app_code}/{revision}/{*path}",
        "GET /micro-proxy/{app_code}/{revision}/{*path}",
    ),
];

/// 初始化或运维命令使用：只连接目标库，启动时同步平台原生接口声明。
pub async fn synchronize_native(pool: &sqlx::PgPool) -> anyhow::Result<SyncResult> {
    use sha2::{Digest, Sha256};

    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout='3s'")
        .execute(&mut *tx)
        .await?;
    // 多实例同时启动时串行同步，避免端点或操作唯一键竞争。
    sqlx::query("SELECT pg_advisory_xact_lock(764351204988214)")
        .execute(&mut *tx)
        .await?;
    let system_id: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow::anyhow!("平台应用尚未初始化"))?;
    let declarations = native_declarations();
    let declaration_rows = declarations
        .iter()
        .map(|declaration| {
            json!({
                "operation_code": declaration.operation_code,
                "method": declaration.method,
                "route": declaration.route,
            })
        })
        .collect::<Vec<_>>();

    // 端点冲突时保留原来源，避免把手工或第三方端点改成 NATIVE。
    for declaration in &declarations {
        let operation_code = declaration.operation_code.as_str();
        let removed: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM api_operations WHERE application_id=$1 AND operation_code=$2)")
            .bind(system_id).bind(format!("removed-{operation_code}")).fetch_one(&mut *tx).await?;
        if removed {
            continue;
        }
        let method = declaration.method.as_str();
        let route = declaration.route.as_str();
        let digest = hex::encode(Sha256::digest(format!("{method} {route}").as_bytes()));
        let (endpoint_id, _): (Uuid, String) = sqlx::query_as(
            "INSERT INTO api_endpoints(id,application_id,method,route_template,source,contract_digest) \
             VALUES($1,$2,$3,$4,'NATIVE',$5) \
             ON CONFLICT (application_id,method,route_template) DO UPDATE SET \
               contract_digest=CASE WHEN api_endpoints.source='NATIVE' THEN EXCLUDED.contract_digest ELSE api_endpoints.contract_digest END, \
               updated_at=CASE WHEN api_endpoints.source='NATIVE' AND api_endpoints.contract_digest IS DISTINCT FROM EXCLUDED.contract_digest \
                 THEN clock_timestamp() ELSE api_endpoints.updated_at END \
             RETURNING id,source",
        )
        .bind(Uuid::now_v7())
        .bind(system_id)
        .bind(method)
        .bind(route)
        .bind(&digest)
        .fetch_one(&mut *tx)
        .await?;
        let existing: Option<(Uuid, String, String)> = sqlx::query_as(
            "SELECT o.id,e.method,e.route_template FROM api_operations o \
             JOIN api_endpoints e ON e.id=o.endpoint_id \
             WHERE o.application_id=$1 AND o.operation_code=$2",
        )
        .bind(system_id)
        .bind(operation_code)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((operation_id, existing_method, existing_route)) = existing {
            anyhow::ensure!(
                existing_method == method && existing_route == route,
                "接口操作编号已被其他路径占用: {operation_code}"
            );
            sqlx::query(
                "UPDATE api_operations SET endpoint_id=$2,variant_key=$3, \
                 updated_at=CASE WHEN endpoint_id IS DISTINCT FROM $2 OR variant_key IS DISTINCT FROM $3 \
                   THEN clock_timestamp() ELSE updated_at END \
                 WHERE id=$1",
            )
            .bind(operation_id)
            .bind(endpoint_id)
            .bind(&declaration.variant_key)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name,function_requirement,status,primary_menu_id,remarks) \
                 VALUES($1,$2,$3,$4,$5,$6,'','ENABLED',NULL,$7)",
            )
            .bind(Uuid::now_v7())
            .bind(system_id)
            .bind(endpoint_id)
            .bind(operation_code)
            .bind(&declaration.variant_key)
            .bind(&declaration.name)
            .bind(&declaration.remarks)
            .execute(&mut *tx)
            .await?;
        }
        // 升级时补齐自动生成的原始方法/路径名和未初始化备注；显式空备注保留。
        sqlx::query("UPDATE api_operations SET name=CASE WHEN name=$3 THEN $4 ELSE name END,remarks=COALESCE(remarks,$5),updated_at=clock_timestamp() WHERE application_id=$1 AND operation_code=$2 AND ((name=$3 AND name<>$4) OR remarks IS NULL)")
            .bind(system_id).bind(operation_code).bind(format!("{method} {route}")).bind(&declaration.name).bind(&declaration.remarks).execute(&mut *tx).await?;
    }

    // 页面和按钮均由显式调用关系登记；不覆盖管理端保存过的菜单引用。
    let menus: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT id,COALESCE(path,''),COALESCE(permission,''),type FROM menus WHERE application_id=$1 AND status='ENABLED' AND type IN ('MENU','BUTTON') ORDER BY sort_order,id"
    ).bind(system_id).fetch_all(&mut *tx).await?;
    for declaration in &declarations {
        let code = declaration.operation_code.as_str();
        let mut desired = Vec::new();
        for permission in native_button_permissions(code) {
            if let Some(menu) = menus.iter().find(|m| m.2 == *permission && m.3 == "BUTTON") {
                if !desired.contains(&menu.0) {
                    desired.push(menu.0);
                }
            }
        }
        let menu_path = native_menu_path(code, &declaration.route);
        for path in menu_path
            .into_iter()
            .chain(native_shared_menu_paths(code).iter().copied())
        {
            if let Some(menu) = menus.iter().find(|m| m.1 == path && m.3 == "MENU") {
                if !desired.contains(&menu.0) {
                    desired.push(menu.0);
                }
            }
        }
        let operation: Option<(Uuid, i64, Option<Uuid>)> = sqlx::query_as(
            "SELECT id,config_version,primary_menu_id FROM api_operations WHERE application_id=$1 AND operation_code=$2"
        ).bind(system_id).bind(code).fetch_optional(&mut *tx).await?;
        if let Some((operation, version, primary)) = operation {
            let current: Vec<Uuid> = sqlx::query_scalar(
                "SELECT menu_id FROM api_menu_operation_refs WHERE operation_id=$1",
            )
            .bind(operation)
            .fetch_all(&mut *tx)
            .await?;
            // v1 且引用仍属于声明集合的是初始化资料，可补齐遗漏；管理端编辑会增加版本。
            // 保留额外自定义引用，不因启动而改变管理员维护结果。
            if version == 1
                && current.iter().all(|id| desired.contains(id))
                && primary.is_none_or(|id| desired.contains(&id))
            {
                for menu in &desired {
                    sqlx::query("INSERT INTO api_menu_operation_refs(application_id,menu_id,operation_id) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
                        .bind(system_id).bind(menu).bind(operation).execute(&mut *tx).await?;
                }
                if let Some(menu) = desired.first() {
                    sqlx::query("UPDATE api_operations SET primary_menu_id=$2 WHERE id=$1 AND primary_menu_id IS DISTINCT FROM $2")
                        .bind(operation).bind(menu).execute(&mut *tx).await?;
                }
            }
        }
    }

    // 按操作编号、方法和路径删除失效声明；同一端点上的其他业务操作不受影响。
    sqlx::query(
        "DELETE FROM api_operations o USING api_endpoints e \
         WHERE e.id=o.endpoint_id AND o.application_id=$1 AND o.operation_code LIKE 'native-%' \
           AND NOT EXISTS ( \
             SELECT 1 FROM jsonb_to_recordset($2::jsonb) AS d(operation_code text,method text,route text) \
             WHERE d.operation_code=o.operation_code AND d.method=e.method AND d.route=e.route_template \
           )",
    )
    .bind(system_id)
    .bind(json!(declaration_rows))
    .execute(&mut *tx)
    .await?;

    // 仅清理不再被任何操作引用的原生端点；手工或第三方端点始终保留。
    sqlx::query(
        "DELETE FROM api_endpoints e \
         WHERE e.application_id=$1 AND e.source='NATIVE' \
           AND NOT EXISTS (SELECT 1 FROM api_operations o WHERE o.endpoint_id=e.id)",
    )
    .bind(system_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(SyncResult {
        declared: declarations.len(),
    })
}

/// 菜单引用表达真实入口与调用复用关系，不代替处理器的条件权限校验。
fn native_button_permissions(code: &str) -> &'static [&'static str] {
    match code {
        "native-get-api-memberships-id-position-assignments" => &["system:position:assign"],
        "native-put-api-memberships-id-position-assignments" => {
            &["system:position:assign", "system:user:write"]
        }
        "native-get-api-memberships-id-departments"
        | "native-put-api-memberships-id-departments" => &["system:user:write"],
        "native-get-api-memberships-id-roles" | "native-put-api-memberships-id-roles" => {
            &["system:role:assign"]
        }
        // 员工和客户共用端点，处理器按 memberType 选择权限；两个入口引用同一操作。
        "native-post-api-memberships"
        | "native-delete-api-memberships-id"
        | "native-put-api-memberships-id-status"
        | "native-post-api-memberships-id-second-identity"
        | "native-post-api-memberships-id-replace-identity" => {
            &["system:user:write", "system:customer:write"]
        }
        "native-user-create"
        | "native-user-delete"
        | "native-user-update"
        | "native-user-status"
        | "native-user-batch-status" => &["system:account:write"],
        "native-user-reset-password" => &["system:account:reset-password"],
        "native-user-account-operation-status" | "native-user-account-operation-recover" => {
            &["system:account:write", "system:account:reset-password"]
        }
        "native-tenant-authorizations" | "native-get-api-tenants-id-authorizations" => {
            &["system:tenant:auth"]
        }
        "native-interface-catalog-update"
        | "native-interface-catalog-remove"
        | "native-interface-catalog-register" => &["system:interface:write"],
        "native-post-api-admin-session-users-id-revoke-all"
        | "native-post-api-admin-sessions-id-revoke" => &["system:session:revoke"],
        "native-get-api-identity-clients"
        | "native-get-api-identity-clients-id"
        | "native-get-api-identity-applications-id-projection" => &["system:oauth:view"],
        "native-post-api-identity-clients" => &["system:oauth:register"],
        "native-post-api-identity-clients-id-credentials" => &["system:oauth:rotate"],
        "native-post-api-identity-clients-id-credentials-revoke" => &["system:oauth:disable"],
        // PATCH 按停用或配置字段判断权限，不能强行归为其中一个按钮。
        "native-patch-api-identity-clients-id" => &["system:oauth:disable", "system:oauth:scopes"],
        "native-put-api-identity-applications-id-projection" => &["system:oauth:scopes"],
        "native-get-api-identity-client-operations-id" => &[
            "system:oauth:register",
            "system:oauth:rotate",
            "system:oauth:disable",
            "system:oauth:scopes",
        ],
        "native-get-api-identity-applications-operations-id" => &["system:oauth:scopes"],
        // 预览、候选、结果查询由 kind/原操作判权，各使用入口共享同一端点。
        "native-post-api-permission-previews" | "native-get-api-permission-operations-id" => &[
            "system:user:write",
            "system:position:assign",
            "system:role:assign",
        ],
        "native-get-api-permission-options" => &[
            "system:user:write",
            "system:position:assign",
            "system:role:assign",
        ],
        _ => &[],
    }
}
fn native_shared_menu_paths(code: &str) -> &'static [&'static str] {
    match code {
        "native-get-api-monitor-overview" => &["/dashboard"],
        "native-post-api-permission-previews"
        | "native-get-api-permission-operations-id"
        | "native-get-api-permission-options" => &[
            "/system/users",
            "/system/authorizations",
        ],
        "native-tenant-authorizations"
        | "native-get-api-tenants-id-authorizations"
        | "native-organization-authorizations"
        | "native-get-api-organizations-id-authorizations" => &["/system/authorizations"],
        _ => &[],
    }
}

fn native_menu_path(code: &str, route: &str) -> Option<&'static str> {
    if code.starts_with("native-customer-member-") || code == "native-customer-user-list" {
        return Some("/system/customers");
    }
    if route.starts_with("/api/memberships") || route.starts_with("/api/users") {
        return Some("/system/users");
    }
    for (prefix, path) in [
        ("/api/interface-catalog", "/system/api-catalog"),
        ("/api/applications", "/system/applications"),
        ("/api/tenants", "/system/tenants"),
        ("/api/organizations", "/system/organizations"),
        ("/api/departments", "/system/departments"),
        ("/api/positions", "/system/positions"),
        ("/api/roles", "/system/roles"),
        ("/api/menus", "/system/menus"),
        ("/api/authorizations", "/system/authorizations"),
        ("/api/regions", "/system/regions"),
        ("/api/audit-logs", "/system/audit-logs"),
        ("/api/admin/session", "/system/sessions"),
        ("/api/platform/settings", "/system/settings"),
        ("/api/identity/clients", "/system/oauth/clients"),
        ("/api/identity/client-operations", "/system/oauth/clients"),
        ("/api/identity/applications", "/system/oauth/clients"),
        ("/api/auth/sessions", "/system/sessions"),
        ("/api/monitor", "/system/monitor"),
        ("/api/dashboard", "/dashboard"),
    ] {
        if route.starts_with(prefix) {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn valid_method(value: &str) -> bool {
        matches!(value, "GET" | "POST" | "PUT" | "PATCH" | "DELETE")
    }

    fn valid_route(value: &str) -> bool {
        value.starts_with('/')
            && !value.starts_with("//")
            && !value.contains(['?', '#', '\\'])
            && value.len() <= 300
    }

    fn valid_identifier(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= 100
            && value.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    }

    #[test]
    fn combined_native_declarations_have_unique_operations_and_endpoint_variants() {
        let mut codes = HashSet::new();
        let mut variants = HashSet::new();
        for declaration in native_declarations() {
            assert!(
                codes.insert(declaration.operation_code.clone()),
                "duplicate operation: {}",
                declaration.operation_code
            );
            assert!(
                variants.insert((
                    declaration.method.clone(),
                    declaration.route.clone(),
                    declaration.variant_key.clone()
                )),
                "duplicate endpoint variant: {} {} {}",
                declaration.method,
                declaration.route,
                declaration.variant_key
            );
        }
    }

    #[test]
    fn every_native_operation_has_a_readable_name_and_purpose() {
        let codes: HashSet<_> = metadata::DESCRIPTIONS.iter().map(|d| d.0).collect();
        assert_eq!(codes.len(), metadata::DESCRIPTIONS.len());
        assert_eq!(codes.len(), NATIVE_API_DECLARATIONS.len());
        for (code, _, _, _) in NATIVE_API_DECLARATIONS {
            let (name, remarks) = metadata::description(code);
            assert!(!name.is_empty() && name.chars().count() <= 100);
            assert!(!remarks.is_empty() && remarks.chars().count() <= 1000);
            assert!(!name.starts_with("GET ") && !name.starts_with("POST "));
        }
        assert!(metadata::description("native-post-api-permission-previews")
            .0
            .contains("预览"));
        assert!(metadata::description("native-application-create")
            .0
            .contains("创建"));
        assert!(
            metadata::description("native-post-api-apps-appcode-authorize")
                .0
                .contains("计算")
        );
    }

    #[test]
    fn every_builtin_button_has_a_declared_operation() {
        let covered: HashSet<_> = NATIVE_API_DECLARATIONS
            .iter()
            .flat_map(|d| native_button_permissions(d.0).iter().copied())
            .collect();
        for permission in [
            "system:account:reset-password",
            "system:account:write",
            "system:customer:write",
            "system:interface:write",
            "system:oauth:disable",
            "system:oauth:register",
            "system:oauth:rotate",
            "system:oauth:scopes",
            "system:oauth:view",
            "system:position:assign",
            "system:role:assign",
            "system:session:revoke",
            "system:tenant:auth",
            "system:user:write",
        ] {
            assert!(
                covered.contains(permission),
                "按钮缺少真实接口引用: {permission}"
            );
        }
        assert!(
            native_button_permissions("native-put-api-memberships-id-position-assignments")
                .contains(&"system:position:assign")
        );
        assert_eq!(
            native_shared_menu_paths("native-get-api-monitor-overview"),
            &["/dashboard"]
        );
    }

    #[test]
    fn native_catalog_excludes_incomplete_proxy_guards_but_keeps_real_proxy() {
        let routes: HashSet<_> = native_declarations().into_iter().map(|d| d.route).collect();
        for route in ["/micro-proxy", "/micro-proxy/", "/micro-proxy/{app_code}", "/micro-proxy/{app_code}/"] {
            assert!(!routes.contains(route), "防御性 404 不是可用接口: {route}");
        }
        for route in ["/micro-proxy/{app_code}/{revision}", "/micro-proxy/{app_code}/{revision}/", "/micro-proxy/{app_code}/{revision}/{*path}"] {
            assert!(routes.contains(route), "真实代理接口不可缺失: {route}");
        }
    }

    #[test]
    fn native_declarations_are_unique_and_well_formed() {
        let mut codes = HashSet::new();
        let mut operations = HashSet::new();
        for (code, variant, name, endpoint) in NATIVE_API_DECLARATIONS {
            assert!(code.starts_with("native-"), "{code}");
            assert!(valid_identifier(code), "{code}");
            assert!(valid_identifier(variant), "{variant}");
            assert!(!name.trim().is_empty());
            assert!(codes.insert(code), "重复操作编号 {code}");
            let (method, route) = endpoint.split_once(' ').expect("native endpoint");
            assert!(valid_method(method), "{method}");
            assert!(valid_route(route), "{route}");
            assert!(
                operations.insert((method, route, variant)),
                "同一端点存在重复业务变体 {endpoint} / {variant}"
            );
        }
    }
}
