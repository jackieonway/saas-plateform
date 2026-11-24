import type { MenuNode } from "@/api/types"
import { routeMenuAccess, type RouteAuthorizationInput } from "./route-policy"

/** 侧边栏及业务内菜单目录复用同一份当前身份导航规则。 */
export function navigationMenuTree(nodes: readonly MenuNode[], policy: RouteAuthorizationInput): MenuNode[] {
  return nodes.flatMap(node => {
    if (node.visible === false || node.type === "BUTTON") return []
    const children = navigationMenuTree(node.children ?? [], policy)
    return children.length || routeMenuAccess(node, policy) ? [{ ...node, children }] : []
  })
}
