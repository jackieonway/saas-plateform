//! 平台原生接口声明与同步。只维护 NATIVE 来源，不触碰手工或第三方记录。
use serde_json::json;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncResult {
    pub declared: usize,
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
        "native-application-managed-deployments",
        "default",
        "托管部署列表",
        "GET /api/applications/{app}/managed-deployments",
    ),
    (
        "native-post-api-applications-app-managed-deployments",
        "default",
        "POST /api/applications/{app}/managed-deployments",
        "POST /api/applications/{app}/managed-deployments",
    ),
    (
        "native-post-api-applications-app-managed-deployments-job-cleanup",
        "default",
        "POST /api/applications/{app}/managed-deployments/{job}/cleanup",
        "POST /api/applications/{app}/managed-deployments/{job}/cleanup",
    ),
    (
        "native-post-api-applications-app-managed-deployments-job-retry",
        "default",
        "POST /api/applications/{app}/managed-deployments/{job}/retry",
        "POST /api/applications/{app}/managed-deployments/{job}/retry",
    ),
    (
        "native-application-zip-distributions",
        "default",
        "压缩包分发列表",
        "GET /api/applications/{app}/zip-distributions",
    ),
    (
        "native-post-api-applications-app-zip-distributions",
        "default",
        "POST /api/applications/{app}/zip-distributions",
        "POST /api/applications/{app}/zip-distributions",
    ),
    (
        "native-post-api-applications-app-zip-distributions-job-retry",
        "default",
        "POST /api/applications/{app}/zip-distributions/{job}/retry",
        "POST /api/applications/{app}/zip-distributions/{job}/retry",
    ),
    (
        "native-post-api-applications-app-zip-distributions-job-verify",
        "default",
        "POST /api/applications/{app}/zip-distributions/{job}/verify",
        "POST /api/applications/{app}/zip-distributions/{job}/verify",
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
        "native-data-policy-list",
        "default",
        "数据策略列表",
        "GET /api/data-policies",
    ),
    (
        "native-data-policy-create",
        "default",
        "新增数据策略",
        "POST /api/data-policies",
    ),
    (
        "native-data-policy-catalog",
        "default",
        "数据策略目录",
        "GET /api/data-policies/catalog",
    ),
    (
        "native-delete-api-data-policies-query-endpoints",
        "default",
        "DELETE /api/data-policies/query-endpoints",
        "DELETE /api/data-policies/query-endpoints",
    ),
    (
        "native-post-api-data-policies-query-endpoints",
        "default",
        "POST /api/data-policies/query-endpoints",
        "POST /api/data-policies/query-endpoints",
    ),
    (
        "native-put-api-data-policies-query-endpoints",
        "default",
        "PUT /api/data-policies/query-endpoints",
        "PUT /api/data-policies/query-endpoints",
    ),
    (
        "native-get-api-data-policies-query-endpoints-catalog",
        "default",
        "GET /api/data-policies/query-endpoints/catalog",
        "GET /api/data-policies/query-endpoints/catalog",
    ),
    (
        "native-put-api-data-policies-query-endpoints-platform",
        "default",
        "PUT /api/data-policies/query-endpoints/platform",
        "PUT /api/data-policies/query-endpoints/platform",
    ),
    (
        "native-data-policy-detail",
        "default",
        "数据策略详情",
        "GET /api/data-policies/{id}",
    ),
    (
        "native-data-policy-draft",
        "default",
        "保存数据策略草稿",
        "PUT /api/data-policies/{id}/draft",
    ),
    (
        "native-post-api-data-policies-id-preview",
        "default",
        "POST /api/data-policies/{id}/preview",
        "POST /api/data-policies/{id}/preview",
    ),
    (
        "native-data-policy-publish",
        "default",
        "发布数据策略",
        "POST /api/data-policies/{id}/publish",
    ),
    (
        "native-get-api-data-policies-id-references",
        "default",
        "GET /api/data-policies/{id}/references",
        "GET /api/data-policies/{id}/references",
    ),
    (
        "native-data-policy-status",
        "default",
        "维护数据策略状态",
        "PUT /api/data-policies/{id}/status",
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
        "native-post-api-deployment-agent-target-claim",
        "default",
        "POST /api/deployment-agent/{target}/claim",
        "POST /api/deployment-agent/{target}/claim",
    ),
    (
        "native-post-api-deployment-agent-target-jobs-job-receipt",
        "default",
        "POST /api/deployment-agent/{target}/jobs/{job}/receipt",
        "POST /api/deployment-agent/{target}/jobs/{job}/receipt",
    ),
    (
        "native-get-api-deployment-targets",
        "default",
        "GET /api/deployment-targets",
        "GET /api/deployment-targets",
    ),
    (
        "native-get-api-distribution-targets",
        "default",
        "GET /api/distribution-targets",
        "GET /api/distribution-targets",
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
        "native-interface-catalog-verify",
        "default",
        "核验接口执行接入",
        "POST /api/interface-catalog/operations/{id}/integration-verifications",
    ),
    (
        "native-interface-catalog-references",
        "default",
        "维护接口菜单引用",
        "PUT /api/interface-catalog/operations/{id}/menu-references",
    ),
    (
        "native-interface-catalog-settings",
        "default",
        "维护接口操作设置",
        "PUT /api/interface-catalog/operations/{id}/settings",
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
        "native-get-api-memberships",
        "default",
        "GET /api/memberships",
        "GET /api/memberships",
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
        "native-get-api-memberships-id",
        "default",
        "GET /api/memberships/{id}",
        "GET /api/memberships/{id}",
    ),
    (
        "native-member-customization-read",
        "default",
        "读取个人权限收缩",
        "GET /api/memberships/{id}/customizations",
    ),
    (
        "native-member-customization-write",
        "default",
        "维护个人权限收缩",
        "PUT /api/memberships/{id}/customizations",
    ),
    (
        "native-post-api-memberships-id-customizations-preview",
        "default",
        "POST /api/memberships/{id}/customizations/preview",
        "POST /api/memberships/{id}/customizations/preview",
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
        "native-effective-authorization",
        "default",
        "成员有效权限",
        "GET /api/memberships/{id}/effective-authorization",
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
        "native-get-api-notifications-legacy",
        "default",
        "GET /api/notifications/legacy",
        "GET /api/notifications/legacy",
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
        "native-get-api-organizations-tree",
        "default",
        "GET /api/organizations/tree",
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
        "native-position-data-policy",
        "default",
        "岗位数据策略",
        "GET /api/positions/{id}/data-policies",
    ),
    (
        "native-put-api-positions-id-data-policies",
        "default",
        "PUT /api/positions/{id}/data-policies",
        "PUT /api/positions/{id}/data-policies",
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
        "native-get-api-zip-distribution-route-ready",
        "default",
        "GET /api/zip-distribution/route-ready",
        "GET /api/zip-distribution/route-ready",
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
        "native-get-micro-proxy",
        "default",
        "GET /micro-proxy",
        "GET /micro-proxy",
    ),
    (
        "native-get-micro-proxy-x",
        "default",
        "GET /micro-proxy/",
        "GET /micro-proxy/",
    ),
    (
        "native-get-micro-proxy-app-code",
        "default",
        "GET /micro-proxy/{app_code}",
        "GET /micro-proxy/{app_code}",
    ),
    (
        "native-get-micro-proxy-app-code-x",
        "default",
        "GET /micro-proxy/{app_code}/",
        "GET /micro-proxy/{app_code}/",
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
    let declarations = NATIVE_API_DECLARATIONS
        .iter()
        .map(|(operation_code, _, _, endpoint)| {
            let (method, route) = endpoint.split_once(' ').expect("native endpoint");
            json!({
                "operation_code": operation_code,
                "method": method,
                "route": route,
            })
        })
        .collect::<Vec<_>>();

    // 端点冲突时保留原来源，避免把手工或第三方端点改成 NATIVE。
    for (operation_code, variant_key, _, endpoint) in NATIVE_API_DECLARATIONS {
        let (method, route) = endpoint.split_once(' ').expect("native endpoint");
        let digest = hex::encode(Sha256::digest(endpoint.as_bytes()));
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
            .bind(variant_key)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name,function_requirement,status,supports_data_permission,primary_menu_id) \
                 VALUES($1,$2,$3,$4,$5,$6,'','ENABLED',false,NULL)",
            )
            .bind(Uuid::now_v7())
            .bind(system_id)
            .bind(endpoint_id)
            .bind(operation_code)
            .bind(variant_key)
            .bind(format!("{method} {route}"))
            .execute(&mut *tx)
            .await?;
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
    .bind(json!(declarations))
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
        declared: NATIVE_API_DECLARATIONS.len(),
    })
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
