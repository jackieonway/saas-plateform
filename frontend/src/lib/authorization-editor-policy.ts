import type { AuthorizationResp } from "@/api/types"
import type { QueryClient } from "@tanstack/react-query"

/** Role assignment consumes the organization's existing grants, never its available candidates. */
export function roleMenuOptions(data: AuthorizationResp | undefined): AuthorizationResp | undefined {
  if (!data) return undefined
  const applications = data.applications.filter(application => application.authorized)
  return {
    ...data,
    applications,
    menus: Object.fromEntries(applications.map(application => [
      application.id,
      (data.menus[application.id] ?? []).filter(menu => menu.authorized),
    ])),
  }
}

export function assertAuthorizationWritable(data: AuthorizationResp | undefined): void {
  if (data?.canManage !== true) {
    throw new Error(data?.readOnlyReason || "当前授权范围仅可查看，请联系上级管理员")
  }
}

/** Update navigation and every authorization editor together after a committed change. */
export async function refreshAuthorizationViews(queryClient: Pick<QueryClient, "invalidateQueries">): Promise<void> {
  await Promise.all([
    "profile", "permissions", "auth-menus", "authorizations", "role-menu-options",
    "role-menus", "roles", "role-users", "user-roles", "menus-tree", "tenants",
  ].map(name => queryClient.invalidateQueries({ queryKey: [name] })))
}

export function canMaintainDataGrants(platformContext: boolean | undefined, permissions: ReadonlySet<string>): boolean {
  return platformContext === true && permissions.has("system:data-grant:write")
}
