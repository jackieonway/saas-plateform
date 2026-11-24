import type { CustomizationCatalog, EffectiveApplication } from "@/api/member-customizations"
import { Badge } from "@/components/ui/badge"
import { pairLabel, relationLabels } from "../data-policies/policy-model"

export function EffectiveAuthorization({ applications, catalog, heading = "最终有效权限" }: { applications: EffectiveApplication[]; catalog?: CustomizationCatalog; heading?: string }) {
  const name = (id: string, kind: "positions" | "policies" | "departments" | "organizationOptions") => {
    const row = catalog?.[kind].find(x => x.id === id)
    return row && "path" in row && typeof row.path === "string" ? row.path : row?.name ?? id
  }
  function predicate(value: unknown): string {
    if (value === null) return "未设置"
    if (!Array.isArray(value) || !value.length) return "空集（不匹配任何对象）"
    return value.map(group => Array.isArray(group) ? group.map(atom => {
      if (atom.Organizations) return `组织：${atom.Organizations.map((id: string) => name(id, "organizationOptions")).join("、") || "空集"}`
      if (atom.Departments) return `部门：${atom.Departments.map((id: string) => name(id, "departments")).join("、") || "空集"}`
      return `仅当前成员 ${atom.SelfMember}`
    }).join(" 且 ") : "未知条件").join("；或 ")
  }
  return <section className="min-w-0 space-y-3" aria-label={heading}><h3 className="font-semibold">{heading}</h3>
    {!applications.length && <p className="text-sm text-muted-foreground">没有可求值的应用；不因此提供任何权限。</p>}
    {applications.map(app => <article key={app.applicationId} className="min-w-0 space-y-3 rounded-lg border bg-card p-4">
      <header className="flex flex-wrap justify-between gap-2"><strong>{catalog?.applications.find(a => a.id === app.applicationId)?.name ?? app.applicationId}</strong><Badge variant="outline">有效至 {new Date(app.expiresAt).toLocaleString()}</Badge></header>
      <p className="break-all text-xs text-muted-foreground">硬边界裁剪：{app.hardBoundary.map(id => name(id, "organizationOptions")).join("、") || "空集"}。所有公共并集与个人条件均受此边界约束。</p>
      <details><summary className="cursor-pointer text-sm">功能并集、角色来源与个人排除</summary><ul className="mt-2 space-y-1 text-sm">{Object.entries(app.functions).map(([id, f]) => <li key={id} className="break-all"><Badge variant={f.allowed ? "secondary" : "outline"}>{f.allowed ? "允许" : "拒绝"}</Badge> <span title={f.code}>{f.label ?? catalog?.applications.find(a=>a.id===app.applicationId)?.functions.find(p=>p.id===id)?.label ?? "未命名功能"}</span> · {f.roles.length} 个角色来源{f.excluded ? " · 已个人排除" : ""}{!f.within_ceiling ? " · 超出功能上限" : ""}{!!f.requires.length && ` · 依赖 ${f.requires.map(dep => app.functions[dep]?.label ?? app.functions[dep]?.code ?? "未登记功能").join("、")}`}</li>)}</ul></details>
      {!Object.keys(app.resources).length && <p className="text-sm text-muted-foreground">没有岗位公共数据来源。休眠的个人限制仍保留，不自动删除。</p>}
      {Object.entries(app.resources).flatMap(([resource, actions]) => Object.entries(actions).map(([action, data]) => <section key={`${resource}:${action}`} className="space-y-2 border-t pt-3 text-sm">
        <div className="flex flex-wrap items-center gap-2"><h4 className="font-medium">{pairLabel(resource, action)}</h4><Badge variant={data.disabled ? "destructive" : "outline"}>{data.disabled ? "已关闭" : data.sources.length ? "按并集与个人条件求值" : "无公共来源"}</Badge></div>
        <p>公共并集：{data.sources.length} 条任职来源（任一匹配）。最终结果 = 公共并集 ∩ 硬边界 ∩ 保留范围 − 排除范围；关闭查询时优先拒绝，同时仍须功能允许。</p>
        <ul className="space-y-1">{data.sources.map((source, index) => <li key={`${source.assignment}:${source.policy}:${index}`} className="rounded-md bg-muted/40 p-2"><span className="font-medium">{name(source.position, "positions")}</span> · 任职部门：{source.department ? name(source.department, "departments") : "组织级任职"} · {name(source.policy, "policies")} v{source.revision}<p className="break-all text-xs">{predicate(source.predicate)}</p><p className="text-xs text-muted-foreground">原始条件：{source.rule.allow.anyOf.flatMap(g => g.allOf).map(c => "relation" in c ? relationLabels[c.relation] : c.type === "DEPARTMENT_SET" ? "指定部门" : "指定组织").join("、") || "空集"}</p></li>)}</ul>
        <p className="break-all">保留范围：{predicate(data.retain)}</p><p className="break-all">排除范围：{predicate(data.exclude)}</p>
      </section>))}
      <details className="text-xs text-muted-foreground"><summary>授权版本</summary><p className="break-all">{app.version}</p></details>
    </article>)}
  </section>
}
