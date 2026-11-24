import { useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { ShieldCheck } from "lucide-react"
import { QueryWorkspace as Workspace } from "./QueryWorkspace"
import { PlatformQueryDirectory } from "./PlatformQueryDirectory"
import { MemberAuthorizationLookup } from "./MemberAuthorizationLookup"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { dataPoliciesApi } from "@/api/data-policies"
import { PageHeader } from "@/components/layout/PageHeader"
import { Button } from "@/components/ui/button"
import { ErrorState } from "@/components/states"
import { EntityTreePicker } from "@/components/EntityTreePicker"
import { policyOrganizationTree } from "./organization-tree"
import { usePolicyScope } from "./usePolicyOperation"

export default function DataPoliciesPage() {
  const scope = usePolicyScope()
  const permissions = usePermissionsQuery()
  const [tab, setTab] = useState("policies")
  const canExplain = permissions.isSuccess && permissions.data.permissions.includes("system:effective-authorization:read")
  return <div className="space-y-5"><PageHeader title="数据权限" description="按应用与菜单下的查询接口维护数据权限策略，在岗位中审阅与关联。" icon={<ShieldCheck className="size-5" />} />
    <nav aria-label="数据权限功能" className="flex flex-wrap items-center gap-3 rounded-lg border px-4 py-2 text-sm"><Button variant={tab === "policies" ? "default" : "ghost"} onClick={() => setTab("policies")}>查询接口</Button><Button variant={tab === "interfaces" ? "default" : "ghost"} onClick={() => setTab("interfaces")}>接口目录</Button>{canExplain && <Button variant={tab === "members" ? "default" : "ghost"} onClick={() => setTab("members")}>成员有效权限</Button>}</nav>
    {tab === "members" && canExplain ? <MemberAuthorizationLookup key={scope} /> : tab === "interfaces" ? <PlatformQueryDirectory key={scope} scope={scope} /> : <PolicyDirectory key={scope} scope={scope} />}
  </div>
}
function PolicyDirectory({ scope }: { scope: string }) {
  const [selected, setSelected] = useState("")
  const orgs = useQuery({ queryKey:["data-policies",scope,"organizations"], queryFn:({signal})=>dataPoliciesApi.organizations(signal),retry:false })
  const org = orgs.data?.find(o=>o.id===selected) ?? orgs.data?.[0]
  return <>{orgs.isError ? <ErrorState message={orgs.error.message} onRetry={()=>orgs.refetch()} /> : orgs.isPending ? <p role="status">正在读取受管组织…</p> : !org ? <p className="rounded-lg border p-5">当前身份没有可读取的策略组织。</p> : <Workspace key={org.id} org={org.id} path={org.path} scope={scope} chooser={<div className="flex flex-wrap items-center gap-2 text-sm"><span>策略所属组织</span><EntityTreePicker nodes={policyOrganizationTree(orgs.data ?? [])} value={org.id} selectedLabel={`${org.tenantName} / ${org.path}`} onSelect={id=>{if(id)setSelected(id)}} allowClear={false} ariaLabel="策略所属组织" className="w-full max-w-xl sm:min-w-80" /></div>} />}</>
}
