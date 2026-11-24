import type { PolicyCatalog } from "@/api/data-policies"
import type { MenuNode } from "@/api/types"
import type { RouteAuthorizationInput } from "@/lib/route-policy"
import { navigationMenuTree } from "@/lib/navigation-menu-tree"

/** 菜单身份、父子关系、顺序及名称来自侧边栏的权威导航，查询挂在对应菜单ID下。 */
export function navigationPolicyCatalog(catalog: PolicyCatalog, policy: RouteAuthorizationInput): PolicyCatalog {
  return { ...catalog, applications: catalog.applications.flatMap(app => {
    const evidence = policy.applicationMenus.find(query => query.applicationId === app.id)
    if (evidence?.status !== "success") return []
    const menus: typeof app.menus = []
    function walk(nodes: MenuNode[]) {
      for (const node of nodes) {
        if (node.type !== "BUTTON") menus.push({
          id: node.id, parentId: node.parentId, name: node.title, path: node.path, type: node.type,
          icon: node.icon ?? undefined,
          queries: app.menus.find(menu => menu.id === node.id)?.queries ?? [],
        })
        walk(node.children ?? [])
      }
    }
    walk(navigationMenuTree(evidence.data ?? [], policy))
    return menus.length ? [{ ...app, menus }] : []
  }) }
}
