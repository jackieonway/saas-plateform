import { useState } from "react"
import { dataPoliciesApi, type PolicyCatalog, type PolicyFields, type PolicyRecord } from "@/api/data-policies"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Badge } from "@/components/ui/badge"
import { Impact, PolicyConfirm } from "./PolicyConfirm"
import { PolicyRules, selectClass } from "./PolicyRules"
import { draftError } from "./policy-model"
import { usePolicyOperation } from "./usePolicyOperation"
import type { QuerySelection } from "./QueryDirectory"
export function PolicyEditor({ row, detail, catalog, version, path, canEdit, op, focus }: {focus: QuerySelection; row?: PolicyRecord;detail?:Awaited<ReturnType<typeof dataPoliciesApi.details>>;catalog:PolicyCatalog;version:string;path:string;canEdit:boolean;op:ReturnType<typeof usePolicyOperation>}) {
  const [appId,setAppId]=useState(row?.application_id ?? focus.applicationId)
  const [fields,setFields]=useState<PolicyFields>({name:row?.name??"",code:row?.code??"",rules:row?.draft??[{resource:focus.resource,action:focus.action,allow:{anyOf:[]}}]})
  const [mode,setMode]=useState<"draft"|"publish"|"status"|"history">("draft")
  const app=catalog.applications.find(a=>a.id===appId)
  const edited=!!row && JSON.stringify(fields)!==JSON.stringify({name:row.name,code:row.code,rules:row.draft})
  const editable=canEdit && !op.busy && !op.pending
  const update=(value:Partial<PolicyFields>)=>{op.clearReview();setFields({...fields,...value})}
  const issue=draftError(fields.rules, app)
  const org=catalog.organizationId
  return <article className="min-w-0 space-y-4 rounded-lg border bg-card p-4 sm:p-5">
    <div className="flex flex-wrap items-start justify-between gap-3 border-b pb-3"><div><h2 className="break-all text-lg font-semibold">{row?.name ?? "新建公共策略"}</h2><p className="text-sm text-muted-foreground">{path}</p></div><Badge variant="outline">归属域：组织业务数据</Badge></div>
    {row && <><div className="flex flex-wrap gap-2"><Badge variant="secondary">草稿 v{row.draft_version}</Badge><Badge variant="outline">{row.published_version===null?"未发布":`已发布 v${row.published_version}`}</Badge><Badge variant={row.status==="DISABLED"?"destructive":"outline"}>{row.status==="DISABLED"?"已停用":"已启用"}</Badge></div><div className="flex flex-wrap gap-2" aria-label="策略工作区">{([['draft','草稿'],['publish','发布'],['status','启停'],['history','历史与引用']] as const).map(([id,label])=><Button key={id} size="sm" variant={mode===id?"default":"outline"} disabled={op.busy} onClick={()=>{op.clearReview();setMode(id)}}>{label}</Button>)}</div></>}
    {mode==="draft" && <><fieldset disabled={!editable} className="grid min-w-0 gap-3 sm:grid-cols-2"><label className="sm:col-span-2 grid gap-1 text-sm">应用<select className={selectClass} disabled value={appId} onChange={e=>{setAppId(e.target.value);update({rules:[]})}}><option value="" disabled>选择应用</option>{!app && appId && <option value={appId}>应用不可用</option>}{catalog.applications.map(a=><option key={a.id} value={a.id}>{a.name}{!a.publishable?"（仅草稿）":""}</option>)}</select></label><label className="grid gap-1 text-sm">策略名称<Input value={fields.name} maxLength={100} onChange={e=>update({name:e.target.value})} /></label><label className="grid gap-1 text-sm">策略编码<Input value={fields.code} maxLength={100} onChange={e=>update({code:e.target.value})} /></label></fieldset>
      <PolicyRules fixedPair rules={fields.rules.filter(r=>r.resource===focus.resource && r.action===focus.action)} app={app} catalog={catalog} editable={!!editable} change={rules=>update({rules:fields.rules.map(r=>r.resource===focus.resource && r.action===focus.action ? rules[0] ?? r : r)})} />
      {fields.rules.length>1 && <p className="text-sm text-muted-foreground">该策略还包含其他接口；保存时保留其规则，发布页可查看全部接口。</p>}
      {issue && <p className="text-sm text-muted-foreground">{issue}</p>}
      {canEdit && <PolicyConfirm op={op} orgPath={path} blocked={!!issue||!fields.name.trim()||!/^[A-Za-z0-9_-]+$/.test(fields.code)||(!!row&&!edited)} intent={{kind:row?"draft":"create",target:row?.id??org,version,body:row?fields:{...fields,organizationId:org,applicationId:appId}}} />}
    </>}
    {mode==="publish" && row && <><p className="text-sm">将已保存的草稿 <strong>v{row.draft_version}</strong> 发布为独立版本。{edited&&" 请先保存未提交的草稿编辑。"}{!app?.publishable&&" 当前应用缺少完整消费者等价证明，发布已阻止。"}</p><PolicyRules rules={row.draft} app={app} catalog={catalog} editable={false} change={()=>{}} /><PolicyConfirm summary={<p className="text-sm">发布内容：{row.name} · {app?.name??"应用不可用"} · {row.draft.length} 项资源操作</p>} key="publish" op={op} orgPath={path} blocked={edited||!catalog.canPublish||!app?.publishable} intent={{kind:"publish",target:row.id,version,body:{draftVersion:row.draft_version}}} /></>}
    {mode==="status" && row && <><p className="text-sm">目标状态：{row.status==="ENABLED"?"停用":"启用"}。{row.published_version===null&&"尚无发布版本。"}</p><PolicyConfirm key="status" op={op} orgPath={path} blocked={!catalog.canPublish || (row.status==="DISABLED" && (row.published_version===null||!app?.publishable))} intent={{kind:"status",target:row.id,version,body:{status:row.status==="ENABLED"?"DISABLED":"ENABLED"}}} /></>}
    {mode==="history" && detail && <><Impact value={detail.references} /><div className="border-t pt-3"><h3 className="font-medium">发布历史（最近 50 版）</h3>{!detail.publishedRevisions.length&&<p className="text-sm text-muted-foreground">尚无发布版本。</p>}{[...detail.publishedRevisions].reverse().map(r=><details key={r.version} className="mt-2 rounded-md border p-3"><summary className="cursor-pointer text-sm">v{r.version} · {r.name} · {r.code}</summary><div className="pt-2"><PolicyRules rules={r.rules} app={app} catalog={catalog} editable={false} change={()=>{}} /></div></details>)}</div></>}
  </article>
}
