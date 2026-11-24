import type { PickerNode } from "@/components/EntityTreePicker"

export type PolicyOrganization = {
  id: string; name: string; path: string; tenantId: string; tenantName: string; parentId: string | null
  organizationAncestors?: Array<{ id: string; name: string; parentId: string | null }>
}

/** 可读组织才可选择；权威祖先只作目录，完整展示裁剪组织的真实层级。 */
export function policyOrganizationTree(organizations: PolicyOrganization[]): PickerNode[] {
  const tenants = new Map<string, PickerNode>()
  const key = (tenant: string, id: string) => `${tenant}:${id}`
  const allowed = new Set(organizations.map(org => key(org.tenantId, org.id)))
  const nodes = new Map<string, { node: PickerNode; tenantId: string; parentId: string | null }>()
  for (const org of organizations) {
    if (!tenants.has(org.tenantId)) tenants.set(org.tenantId, { id: `tenant:${org.tenantId}`, name: org.tenantName, selectable: false, children: [] })
    for (const item of [...(org.organizationAncestors ?? []), org]) {
      const id = key(org.tenantId, item.id)
      if (!nodes.has(id)) nodes.set(id, { tenantId: org.tenantId, parentId: item.parentId, node: {
        id: allowed.has(id) ? item.id : `ancestor:${id}`, name: item.name, selectable: allowed.has(id), children: [],
      } })
    }
  }
  for (const { node, tenantId, parentId } of nodes.values()) {
    const parent = parentId ? nodes.get(key(tenantId, parentId))?.node : undefined
    const container = parent ?? tenants.get(tenantId)!
    container.children!.push(node)
  }
  return [...tenants.values()]
}
