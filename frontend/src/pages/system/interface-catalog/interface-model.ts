import type { InterfaceNode, InterfaceOperation } from "@/api/interface-catalog"
export const ALL_INTERFACES = "all"
export const UNASSIGNED_INTERFACES = "unassigned"
/** 菜单选择包含子目录，共享接口在引用的各菜单下展示一次。 */
export function interfacesForMenu(operations: InterfaceOperation[], nodes: InterfaceNode[], selection: string) {
  if (selection === ALL_INTERFACES) return operations
  if (selection === UNASSIGNED_INTERFACES) return operations.filter(o => !o.menuReferences.length)
  const ids = new Set([selection])
  for (let i = 0; i < nodes.length; i++) for (const node of nodes) if (node.parentId && ids.has(node.parentId)) ids.add(node.id)
  return operations.filter(o => o.menuReferences.some(r => ids.has(r.menuId)))
}
