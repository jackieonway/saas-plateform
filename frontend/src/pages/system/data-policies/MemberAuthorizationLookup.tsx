import { useEffect, useMemo, useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { memberCustomizationsApi, type MemberTarget } from "@/api/member-customizations"
import { useAuthStore } from "@/stores/auth"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { Button } from "@/components/ui/button"
import { tenantsApi } from "@/api/tenants"
import { dataPoliciesApi } from "@/api/data-policies"
import { EntityTreePicker } from "@/components/EntityTreePicker"
import { policyOrganizationTree, type PolicyOrganization } from "./organization-tree"
import { membershipsApi, type MembershipRecord } from "@/api/memberships"
import { asArray } from "@/lib/api"
import { ErrorState } from "@/components/states"
import { EffectiveAuthorization } from "../users/EffectiveAuthorization"
import { MemberCustomizationsDialog } from "../users/MemberCustomizationsDialog"

export function MemberAuthorizationLookup() {
  const scope = useAuthStore(s => JSON.stringify([s.sessionId, s.contextKey, s.contextEpoch, s.currentApplicationId]))
  return <Lookup key={scope} scope={scope} />
}
function Lookup({ scope }: { scope: string }) {
  const [fields, setFields] = useState({ tenantId: "", organizationId: "", membershipId: "" })
  const [target, setTarget] = useState<MemberTarget | null>(null)
  const [tenants, setTenants] = useState<Array<{ id: string; name: string }>>([])
  const [orgs, setOrgs] = useState<PolicyOrganization[]>([])
  const [members, setMembers] = useState<MembershipRecord[]>([])
  const targetLabel = target ? `租户 ${tenants.find(t => t.id === target.tenantId)?.name ?? "已选租户"} / 组织 ${orgs.find(o => o.id === target.organizationId)?.path ?? "已选组织"} / 成员 ${(members.find(m => m.id === target.membershipId)?.realName || members.find(m => m.id === target.membershipId)?.username || "已选成员")}` : ""

  useEffect(() => {
    let active = true
    void tenantsApi.options().then(raw => {
      if (active) setTenants(asArray<{ id: string; name: string }>(raw, "tenants"))
    }).catch(() => { if (active) setTenants([]) })
    return () => { active = false }
  }, [])

  useEffect(() => {
    let active = true
    setOrgs([]); setMembers([])
    if (!fields.tenantId) return () => { active = false }
    void dataPoliciesApi.organizations().then(rows => {
      if (!active) return
      setOrgs(rows.filter(row => row.tenantId === fields.tenantId))
    }).catch(() => { if (active) setOrgs([]) })
    return () => { active = false }
  }, [fields.tenantId])

  useEffect(() => {
    let active = true
    setMembers([])
    if (!fields.tenantId || !fields.organizationId) return () => { active = false }
    void membershipsApi.list({ tenantId: fields.tenantId, organizationId: fields.organizationId, size: 200 }).then(page => {
      if (active) setMembers(page.records)
    }).catch(() => { if (active) setMembers([]) })
    return () => { active = false }
  }, [fields.tenantId, fields.organizationId])

  const orgOptions = useMemo(() => policyOrganizationTree(orgs), [orgs])
  const memberOptions = useMemo(() => members.map(m => ({ value: m.id, label: `${m.realName || m.username} · @${m.username} · ${m.memberType === "EMPLOYEE" ? "员工" : "客户"}` })), [members])
  const ready = Boolean(fields.tenantId && fields.organizationId && fields.membershipId)
  const selectClass = "min-w-0 rounded-md border border-input bg-background px-2 py-2 text-sm"
  return <section className="space-y-4"><h2 className="font-semibold">成员有效权限</h2><p className="text-sm text-muted-foreground">按租户、组织与具体成员查询，不使用账号 ID。此入口不授予来源；服务端另查独立解释权限及显式管理边界。</p>
    <form className="grid items-end gap-3 rounded-lg border bg-card p-4 lg:grid-cols-4" onSubmit={e => { e.preventDefault(); if (ready) setTarget({ ...fields }) }}>
      <label className="space-y-1 text-sm">目标租户<select aria-label="目标租户" className={selectClass} value={fields.tenantId} onChange={e => { setTarget(null); setFields({ tenantId: e.target.value, organizationId: "", membershipId: "" }) }}><option value="">选择租户</option>{tenants.map(t => <option key={t.id} value={t.id}>{t.name}</option>)}</select></label>
      <div className="min-w-0 space-y-1 text-sm"><span>目标组织</span><EntityTreePicker ariaLabel="目标组织" nodes={orgOptions} value={fields.organizationId} selectedLabel={orgs.find(o=>o.id===fields.organizationId)?.path} disabled={!fields.tenantId || !orgs.length} onSelect={id => { setTarget(null); setFields({ ...fields, organizationId: id ?? "", membershipId: "" }) }} /></div>
      <label className="space-y-1 text-sm">目标成员<select aria-label="目标成员" className={selectClass} value={fields.membershipId} disabled={!fields.organizationId || !memberOptions.length} onChange={e => { setTarget(null); setFields({ ...fields, membershipId: e.target.value }) }}><option value="">选择成员</option>{memberOptions.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}</select></label>
      <Button type="submit" disabled={!ready}>查询有效权限</Button>
    </form>
    {target && <Result key={JSON.stringify([scope, target])} target={target} scope={scope} label={targetLabel} />}
  </section>
}
function Result({ target, scope, label }: { target: MemberTarget; scope: string; label: string }) {
  const [editing, setEditing] = useState(false)
  const permissions = usePermissionsQuery()
  const canCustomize = permissions.isSuccess && permissions.data.permissions.includes("system:member-customization:read")
  const result = useQuery({ queryKey: ["member-effective-lookup", scope, target], queryFn: ({ signal }) => memberCustomizationsApi.effective(target, signal), retry: false, staleTime: 0 })
  const catalog = useQuery({ queryKey: ["member-customization-catalog", scope, target], queryFn: ({ signal }) => memberCustomizationsApi.read(target, signal), enabled: canCustomize && result.isSuccess, retry: false, staleTime: 0 })
  return <div className="space-y-4"><p className="break-all text-xs">{label}</p>{result.isError ? <ErrorState message={result.error.message} onRetry={() => result.refetch()} /> : result.data ? <><div className="flex gap-2"><Button variant="outline" onClick={() => { void result.refetch(); void catalog.refetch() }}>刷新权威结果</Button>{canCustomize && <Button onClick={() => setEditing(true)}>权限配置</Button>}</div><EffectiveAuthorization applications={result.data.applications} catalog={catalog.data?.catalog} /></> : <p role="status">正在证明目标身份并读取有效权限…</p>}{catalog.isError && <p role="status" className="text-sm">对象目录不可用：{catalog.error.message}。仍保留权威结果中的稳定 ID，不猜测名称。</p>}{editing && <MemberCustomizationsDialog target={target} onClose={() => setEditing(false)} onSaved={() => { void result.refetch(); void catalog.refetch() }} />}</div>
}
