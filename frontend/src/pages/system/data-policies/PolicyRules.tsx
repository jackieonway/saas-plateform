import type { PolicyCatalog, PolicyCondition, PolicyRule } from "@/api/data-policies"
import { Button } from "@/components/ui/button"
import { conditionLabels, conditionTypes, newCondition, pairLabel, relationLabels } from "./policy-model"

export const selectClass = "min-w-0 max-w-full rounded-md border border-input bg-background px-2 py-2 text-sm focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-65"
const orgRelations = ["CURRENT_ORG", "CURRENT_ORG_SUBTREE", "TENANT_WITHIN_CEILING"] as const
const deptRelations = ["MEMBER_DEPARTMENTS", "MEMBER_DEPARTMENT_SUBTREES", "ASSIGNMENT_DEPARTMENT", "ASSIGNMENT_DEPARTMENT_SUBTREE"] as const

export function PolicyRules({ rules, app, catalog, editable, change, personal = false, fixedPair = false }: {
  rules: PolicyRule[]; app?: PolicyCatalog["applications"][number]; catalog: PolicyCatalog; editable: boolean; personal?: boolean; fixedPair?: boolean; change: (rules: PolicyRule[]) => void
}) {
  const setRule = (index: number, rule: PolicyRule) => change(rules.map((row, i) => i === index ? rule : row))
  return <div className="space-y-3">
    {(!rules.length || rules.every(r => !r.allow.anyOf.length)) && <p className="rounded-md border border-dashed p-3 text-sm text-muted-foreground">空条件不匹配任何对象；公共策略不会因此提供来源。</p>}
    {rules.map((rule, ri) => {
      const pair = app?.resources.find(p => p.resource === rule.resource && p.action === rule.action)
      const types = conditionTypes(pair?.conditions ?? [])
      const groups = rule.allow.anyOf
      const setGroups = (anyOf: typeof groups) => setRule(ri, { ...rule, allow: { anyOf } })
      return <section key={ri} className="space-y-3 rounded-lg border bg-card p-4">
        <div className="flex flex-wrap items-center justify-between gap-2"><h3 className="font-medium">{pairLabel(rule.resource, rule.action)}</h3>{editable && !personal && !fixedPair && <Button variant="ghost" size="sm" onClick={() => change(rules.filter((_, i) => i !== ri))}>移除资源操作</Button>}</div>
        {!pair && <p className="text-sm text-destructive">此资源操作不在当前目录中。</p>}
        {groups.map((group, gi) => {
          const setConditions = (allOf: PolicyCondition[]) => setGroups(groups.map((row, i) => i === gi ? { allOf } : row))
          return <fieldset key={gi} className="min-w-0 space-y-3 rounded-xl border border-primary/25 bg-card p-4 shadow-sm ring-1 ring-primary/5">
            <legend className="ml-1 rounded-full border border-primary/30 bg-primary/10 px-2.5 py-1 text-xs font-medium text-primary">条件组 {gi + 1} · 组内全部满足</legend>
            {group.allOf.map((c, ci) => <div key={ci} className="flex flex-wrap items-start gap-2">
              {editable ? <select aria-label={`条件 ${ci + 1} 类型`} className={selectClass} value={c.type} onChange={e => setConditions(group.allOf.map((v,i) => i === ci ? newCondition(e.target.value as PolicyCondition["type"]) : v))}>
                {!types.includes(c.type) && <option value={c.type} disabled>{conditionLabels[c.type]}（已不可用）</option>}
                {types.map(t => <option key={t} value={t}>{conditionLabels[t]}</option>)}
              </select> : <span className="py-2 text-sm">{conditionLabels[c.type]}</span>}
              <ConditionValue personal={personal} value={c} catalog={catalog} editable={editable && types.includes(c.type)} change={v => setConditions(group.allOf.map((row,i) => i === ci ? v : row))} />
              {editable && <Button size="sm" variant="ghost" onClick={() => setConditions(group.allOf.filter((_,i) => i !== ci))}>移除条件</Button>}
            </div>)}
            {editable && <div className="flex flex-wrap gap-2"><Button variant="outline" size="sm" disabled={!types.length || group.allOf.length >= 16} onClick={() => setConditions([...group.allOf, newCondition(types[0])])}>添加条件</Button><Button variant="ghost" size="sm" onClick={() => setGroups(groups.filter((_,i) => i !== gi))}>移除条件组</Button></div>}
          </fieldset>
        })}
        {editable && <Button variant="outline" size="sm" disabled={!types.length || groups.length >= 16} onClick={() => setGroups([...groups,{ allOf: [newCondition(types[0])] }])}>添加条件组（组间任一满足）</Button>}
      </section>
    })}
    {editable && !personal && !fixedPair && <label className="flex flex-wrap items-center gap-2 text-sm">添加资源 / 操作<select className={selectClass} value="" onChange={e => {
      const p = app?.resources[Number(e.target.value)]; if (p) change([...rules,{ resource:p.resource, action:p.action, allow:{ anyOf:[] } }])
    }} disabled={!app || rules.length>=128}>
      <option value="" disabled>选择已登记资源操作</option>{app?.resources.map((p,i) => <option key={`${p.resource}:${p.action}`} value={i} disabled={rules.some(r => r.resource===p.resource && r.action===p.action)}>{pairLabel(p.resource,p.action)}</option>)}
    </select></label>}
  </div>
}

function ConditionValue({ value, catalog, editable, change, personal = false }: { value: PolicyCondition; catalog: PolicyCatalog; editable: boolean; personal: boolean; change: (c: PolicyCondition) => void }) {
  if (value.type === "ORGANIZATION_RELATION") return editable ? <select aria-label="组织范围" className={selectClass} value={value.relation} onChange={e => change({ ...value, relation: e.target.value as typeof value.relation })}>{orgRelations.map(r => <option key={r} value={r}>{relationLabels[r]}</option>)}</select> : <span className="py-2 text-sm">{relationLabels[value.relation]}</span>
  if (value.type === "DEPARTMENT_RELATION") return editable ? <select aria-label="部门范围" className={selectClass} value={value.relation} onChange={e => change({ ...value, relation: e.target.value as typeof value.relation })}>{deptRelations.filter(r => !personal || !r.startsWith("ASSIGNMENT_")).map(r => <option key={r} value={r}>{relationLabels[r]}</option>)}</select> : <span className="py-2 text-sm">{relationLabels[value.relation]}</span>
  if (value.type === "SUBJECT_RELATION") return <span className="py-2 text-sm">当前成员本人</span>
  const options = value.type === "DEPARTMENT_SET" ? catalog.departments : catalog.organizationOptions
  const setItems = (items: typeof value.items) => change({ ...value, items })
  return <div className="min-w-0 space-y-1 text-sm">
    {!value.items.length && <p className="rounded-md border border-dashed bg-muted/20 px-2 py-1.5 text-muted-foreground">空集合（不匹配任何对象）</p>}
    {value.items.map(o => <div key={o.id} className="flex flex-wrap items-center gap-2"><span className="break-all">{options.find(d => d.id === o.id)?.path ?? `目录不可用 · ${o.id}`}</span>
      {editable ? <><select aria-label="对象范围" className={selectClass} value={o.includeDescendants ? "tree" : "self"} onChange={e => setItems(value.items.map(item => item.id === o.id ? { ...item, includeDescendants: e.target.value === "tree" } : item))}><option value="self">本级</option><option value="tree">含下级</option></select><Button variant="ghost" size="sm" onClick={() => setItems(value.items.filter(i => i.id !== o.id))}>移除对象</Button></> : <span>{o.includeDescendants ? "含下级" : "本级"}</span>}
    </div>)}
    {editable && <label className="block space-y-1"><span className="text-xs text-muted-foreground">从目录添加对象</span><select aria-label="添加指定对象" className={selectClass} value="" disabled={value.items.length>=256} onChange={e => setItems([...value.items,{ id:e.target.value,includeDescendants:false }])}><option value="" disabled>选择目录对象</option>{options.filter(d => !value.items.some(i => i.id === d.id)).map(d => <option key={d.id} value={d.id}>{d.path}</option>)}</select></label>}
  </div>
}
