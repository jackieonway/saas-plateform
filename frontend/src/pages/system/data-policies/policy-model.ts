import type { PolicyCatalog, PolicyCondition, PolicyRule } from "@/api/data-policies"

export const conditionLabels = {
  ORGANIZATION_RELATION: "组织关系", ORGANIZATION_SET: "指定组织", DEPARTMENT_RELATION: "部门关系", DEPARTMENT_SET: "指定部门", SUBJECT_RELATION: "本人",
} satisfies Record<PolicyCondition["type"], string>
export const relationLabels = {
  CURRENT_ORG: "当前组织 · 本级", CURRENT_ORG_SUBTREE: "当前组织 · 含下级", TENANT_WITHIN_CEILING: "租户内 · 受上限约束",
  MEMBER_DEPARTMENTS: "所属部门 · 本级", MEMBER_DEPARTMENT_SUBTREES: "所属部门 · 含下级",
  ASSIGNMENT_DEPARTMENT: "任职部门 · 本级", ASSIGNMENT_DEPARTMENT_SUBTREE: "任职部门 · 含下级", MEMBER_SELF: "当前成员本人",
}
export const pairLabel = (resource: string, action: string) => `${({ "employee-member": "员工成员", "customer-member": "客户成员", "notification": "通知" } as Record<string,string>)[resource] ?? resource} / ${action === "read" ? "列表查询" : action === "detail" ? "详情查询" : action === "publish" ? "发布" : action}`
export function conditionTypes(available: string[]) {
  return (Object.keys(conditionLabels) as PolicyCondition["type"][]).filter(type => available.includes(type))
}
export function newCondition(type: PolicyCondition["type"]): PolicyCondition {
  switch(type) {
    case "ORGANIZATION_RELATION": return { type, relation: "CURRENT_ORG_SUBTREE" }
    case "DEPARTMENT_RELATION": return { type, target: "MEMBER_DEPARTMENTS", relation: "MEMBER_DEPARTMENTS" }
    case "SUBJECT_RELATION": return { type, relation: "MEMBER_SELF" }
    case "DEPARTMENT_SET": return { type, target: "MEMBER_DEPARTMENTS", items: [] }
    case "ORGANIZATION_SET": return { type, items: [] }
  }
}
export function draftError(rules: PolicyRule[], app: PolicyCatalog["applications"][number] | undefined) {
  if (!app) return "请选择目录中可用的应用。"
  const keys = new Set<string>()
  for (const rule of rules) {
    const key = JSON.stringify([rule.resource, rule.action])
    const pair = app.resources.find(p => p.resource === rule.resource && p.action === rule.action)
    if (!pair || keys.has(key)) return "有未登记或重复的资源操作，请移除后重试。"
    keys.add(key)
    if (rule.allow.anyOf.some(g => g.allOf.length === 0 || g.allOf.some(c => !pair.conditions.includes(c.type)))) return "条件组不能为空，且只允许当前资源已登记的条件。"
  }
  return null
}
