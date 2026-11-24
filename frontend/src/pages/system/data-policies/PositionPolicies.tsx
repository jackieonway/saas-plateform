import { useState } from "react"
import { useQuery, useQueryClient } from "@tanstack/react-query"
import { dataPoliciesApi, type PolicyDetail, type PolicyCatalog } from "@/api/data-policies"
import type { PositionRecord } from "@/api/positions"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { ErrorState } from "@/components/states"
import { Badge } from "@/components/ui/badge"
import { Impact, OperationNotice, PolicyConfirm } from "./PolicyConfirm"
import { usePolicyOperation, usePolicyScope } from "./usePolicyOperation"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"

export function PositionPolicies({ position, close }: { position: PositionRecord; close: () => void }) {
  const scope=usePolicyScope(), org=position.organizationId
  const client=useQueryClient()
  const detail=useQuery({queryKey:["data-policies",scope,org,"position",position.id],queryFn:({signal})=>dataPoliciesApi.details(position.id,org,true,signal),retry:false})
  const catalog=useQuery({queryKey:["data-policies",scope,org,"catalog"],queryFn:({signal})=>dataPoliciesApi.catalog(org,signal),retry:false})
  const orgs=useQuery({queryKey:["data-policies",scope,"organizations"],queryFn:({signal})=>dataPoliciesApi.organizations(signal),retry:false})
  const op=usePolicyOperation(scope,org,()=>client.invalidateQueries({queryKey:["data-policies",scope,org]}))
  const path=orgs.data?.find(o=>o.id===org)?.path
  return <Dialog open onOpenChange={open=>{if(!open&&!op.busy)close()}}><DialogContent className="sm:max-w-2xl">
    <DialogHeader><DialogTitle>数据权限 · {position.name}</DialogTitle><DialogDescription>只维护该岗位的候选公共策略关联。关联不会分配角色。</DialogDescription></DialogHeader>
    <OperationNotice op={op} />
    {detail.isError||catalog.isError||orgs.isError ? <ErrorState message={(detail.error??catalog.error??orgs.error)?.message} onRetry={()=>{void detail.refetch();void catalog.refetch();void orgs.refetch()}} /> : detail.data&&catalog.data&&path ? <Editor key={detail.data.version} detail={detail.data} catalog={catalog.data} path={path} op={op}/> : orgs.data&&!path ? <p>当前组织不在策略管理目录内。</p> : <p role="status">正在读取岗位策略…</p>}
  </DialogContent></Dialog>
}
function Editor({ detail, catalog, path, op }: {detail:PolicyDetail;catalog:PolicyCatalog;path:string;op:ReturnType<typeof usePolicyOperation>}) {
  const initial=detail.snapshot.links.filter(l=>l.position_id===detail.targetId).map(l=>l.policy_id).sort()
  const [ids,setIds]=useState(initial)
  const candidates=detail.snapshot.policies.filter(p=>initial.includes(p.id)||p.published_version!==null)
  const applications=new Map(catalog.applications.map(a=>[a.id,a]))
  const usable=(p: PolicyDetail["snapshot"]["policies"][number]) => p.published_version!==null && applications.get(p.application_id)?.publishable===true
  const hasUnavailable=ids.some(id=>!candidates.some(p=>p.id===id&&usable(p)))
  return <div className="space-y-4"><p className="break-all text-sm text-muted-foreground">所属组织：{path}</p>
    <Tabs defaultValue="association"><TabsList aria-label="岗位数据权限"><TabsTrigger value="association">策略关联</TabsTrigger><TabsTrigger value="references">影响摘要</TabsTrigger></TabsList><TabsContent value="association" className="space-y-3 pt-3"><fieldset disabled={!detail.canManage||op.busy||!!op.pending} className="space-y-2"><legend className="mb-2 font-medium">同组织策略</legend>
      {!candidates.length&&<p className="rounded-md border border-dashed p-3 text-sm">没有可关联的已发布策略。</p>}
      {candidates.map(p=><label key={p.id} className="flex items-start gap-3 rounded-md border p-3 text-sm"><input className="mt-1" type="checkbox" checked={ids.includes(p.id)} disabled={!usable(p)&&!ids.includes(p.id)} onChange={e=>{op.clearReview();setIds(e.target.checked?[...ids,p.id].sort():ids.filter(id=>id!==p.id))}}/><span className="min-w-0 flex-1 break-all">{p.published_name ?? p.name} <span className="text-muted-foreground">· {applications.get(p.application_id)?.name??"应用不可用"}</span><span className="block text-xs text-muted-foreground">{p.status==="DISABLED"?"停用 · 不提供数据来源":"发布规则请在公共策略的发布历史审阅"}</span></span><Badge variant="outline">{p.published_version===null?"未发布":`发布 v${p.published_version}`}</Badge></label>)}
    </fieldset>
    {!ids.length&&<p className="text-sm text-muted-foreground">没有关联策略，不提供岗位数据来源。</p>}
    {hasUnavailable&&<p className="text-sm text-destructive">完整关联中有不可用策略，请明确解除后重新预览；页面不会自动省略。</p>}

    {detail.canManage&&<PolicyConfirm op={op} orgPath={path} summary={<div className="space-y-1 text-sm"><p>新增：{candidates.filter(p=>ids.includes(p.id)&&!initial.includes(p.id)).map(p=>p.published_name??p.name).join("、")||"无"}</p><p>解除：{candidates.filter(p=>initial.includes(p.id)&&!ids.includes(p.id)).map(p=>p.published_name??p.name).join("、")||"无"}</p></div>} blocked={hasUnavailable||JSON.stringify(initial)===JSON.stringify(ids)} intent={{kind:"links",target:detail.targetId,version:detail.version,body:{policyIds:ids}}} />}
    </TabsContent><TabsContent value="references" className="pt-3"><Impact value={detail.references}/></TabsContent></Tabs>
  </div>
}
