import * as React from "react"
import { useQuery } from "@tanstack/react-query"
import { Link } from "react-router-dom"
import { memberCustomizationsApi, personalRestrictionSchema, type CustomizationTarget, type PersonalRestriction, type CustomizationConfiguration } from "@/api/member-customizations"
import type { PolicyCatalog } from "@/api/data-policies"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { useAuthStore } from "@/stores/auth"
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from "@/components/ui/dialog"
import { Button } from "@/components/ui/button"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { ErrorState } from "@/components/states"
import { PolicyRules, selectClass } from "../data-policies/PolicyRules"
import { pairLabel } from "../data-policies/policy-model"
import { EffectiveAuthorization } from "./EffectiveAuthorization"
import { useMemberCustomizations } from "./useMemberCustomizations"

export function MemberCustomizationsDialog({ target, onClose, onSaved }: { target: CustomizationTarget; onClose: () => void; onSaved: () => void }) {
  const scope = useAuthStore(s => JSON.stringify([s.sessionId, s.contextKey, s.contextEpoch, s.currentApplicationId, target]))
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}><DialogContent className="sm:max-w-6xl"><DialogHeader><DialogTitle>权限</DialogTitle><DialogDescription>配置当前成员的权限限制；只移除或恢复继承，不修改公共角色、岗位与策略。</DialogDescription></DialogHeader><MemberCustomizationWorkspace key={scope} target={target} onSaved={onSaved} /></DialogContent></Dialog>
}

export function MemberCustomizationWorkspace({ target, onSaved }: { target: CustomizationTarget; onSaved: () => void }) {
  const op = useMemberCustomizations(target, onSaved)
  const permissions = usePermissionsQuery()
  const canExplain = permissions.isSuccess && permissions.data.permissions.includes("system:effective-authorization:read")
  const scope = useAuthStore(s => JSON.stringify([s.sessionId, s.contextKey, s.contextEpoch, s.currentApplicationId]))
  const effective = useQuery({ queryKey: ["member-effective", scope, target, op.state?.version], queryFn: ({ signal }) => memberCustomizationsApi.effective(target, signal), enabled: canExplain && !!op.state, retry: false, staleTime: 0 })
  const [selectedApp, setSelectedApp] = React.useState("")
  if (!op.state || !op.draft) return <div className="space-y-3">{op.notice ? <ErrorState message={op.notice} onRetry={op.reload} /> : <p role="status">正在完整读取该成员全部应用的个人配置…</p>}</div>
  const state = op.state, draft = op.draft, catalog = state.catalog
  const ids = Array.from(new Set([...catalog.applications.map(a => a.id), ...draft.functionExclusions.map(f => f.applicationId), ...draft.dataRestrictions.map(d => d.applicationId)]))
  const appId = ids.includes(selectedApp) ? selectedApp : ids[0] ?? ""
  const app = catalog.applications.find(a => a.id === appId)
  const editable = state.canManage && state.capabilities.onlineWrite && !op.busy && !op.pending && !op.blocked
  const update = (value: Partial<CustomizationConfiguration>) => op.update({ ...draft, ...value })
  const setRestriction = (r: PersonalRestriction) => update({ dataRestrictions: [...draft.dataRestrictions.filter(x => x.applicationId !== r.applicationId || x.resource !== r.resource || x.action !== r.action), r] })
  const policyCatalog: PolicyCatalog = { organizationId: state.target.organizationId, applications: catalog.applications.map(a => ({ ...a, menus: [], publishable: a.native, resources: a.resources })), departments: catalog.departments, organizationOptions: catalog.organizationOptions, canPublish: false }
  const dormant = state.sourceStatus.functionExclusions.filter(x => x.dormant).length + state.sourceStatus.dataRestrictions.filter(x => x.dormant).length
  return <div className="min-w-0 space-y-4" data-testid="member-customization-workspace">
    <header className="grid gap-4 rounded-lg border bg-muted/20 p-4 lg:grid-cols-[1fr_auto]"><div className="min-w-0"><h2 className="font-semibold">{catalog.tenant.name} / {catalog.organization.path}</h2><p className="text-xs text-muted-foreground">租户 {catalog.tenant.name}<br />组织 {catalog.organization.path}<br />成员 {catalog.member.realName || catalog.member.username}<span className="font-mono"> · @{catalog.member.username}</span></p>
      <details className="mt-2 text-xs text-muted-foreground"><summary>查看稳定 ID</summary><p className="break-all font-mono">租户 {state.target.tenantId}<br />组织 {state.target.organizationId}<br />成员 {state.target.membershipId}</p></details><p className="mt-2 text-xs">个人配置修订 {state.revision} · 所有应用共用一个完整版本</p></div><dl className="grid grid-cols-3 gap-3 self-start">{([["departments", "所属部门"], ["positions", "岗位任职"], ["roles", "成员角色"]] as const).map(([key, name]) => <div key={key} className="rounded-md border bg-background px-3 py-2 text-center"><dt className="text-xs text-muted-foreground">{name}</dt><dd className="font-mono text-xl">{catalog.counts[key]}<span className="text-sm text-muted-foreground">/8</span></dd></div>)}</dl></header>
    <div className="rounded-lg border-s-4 border-primary bg-muted/30 p-3 text-sm">公共来源只能在角色与岗位中管理。本页是持续收缩：<strong>仅设置排除条件时，未排除的新公共范围仍可进入；固定集合请设置保留条件。</strong>恢复继承和完整集合遗漏项可能增加权限，必须经后端委派复核。</div>
    {!state.canManage && <p role="status" className="rounded-md border p-3 text-sm">只读：{state.readOnlyReason ?? "当前身份无写入资格"}</p>}
    {!!dormant && <p className="text-sm">{dormant} 项限制当前休眠；来源暂时消失不会删除，新增来源仍受已有排除约束。</p>}
    {op.notice && <p role="alert" className="rounded-md border p-3 text-sm">{op.notice}</p>}
    {(op.pending || op.blocked) && <aside className="space-y-2 rounded-md border border-destructive/40 p-3 text-sm"><p>原操作结果未确认，已冻结全部写入，不自动重发。</p>{op.pending && <><p className="break-all font-mono">{op.pending}</p><Button variant="outline" disabled={op.busy} onClick={op.recover}>查询原操作</Button></>}</aside>}
    <div className="flex flex-wrap items-center gap-3"><label className="text-sm">当前应用 <select className={selectClass} value={appId} disabled={op.busy || !!op.pending} onChange={e => { op.reset(); setSelectedApp(e.target.value) }}>{ids.map(id => <option key={id} value={id}>{catalog.applications.find(a => a.id === id)?.name ?? `应用不可用 · ${id}`}</option>)}</select></label><Button className="ml-auto" variant="outline" disabled={!editable} onClick={() => op.update({ functionExclusions: [], dataRestrictions: [] })}>恢复该成员全部继承</Button><Button variant="outline" disabled={op.busy} onClick={op.reload}>重新完整读取</Button></div>
    <div className="grid min-w-0 gap-4 xl:grid-cols-[minmax(17rem,1fr)_minmax(0,2fr)]">
      <section className="min-w-0 space-y-3 rounded-lg border p-4"><h3 className="font-semibold">功能排除 <Badge variant="outline">只移除 / 恢复</Badge></h3><p className="text-xs text-muted-foreground">勾选表示排除规范功能；同功能的重复菜单入口一并受限。取消排除不创造角色来源。</p>
        <fieldset disabled={!editable} className="max-h-80 space-y-2 overflow-auto">{(app?.functions ?? []).map(f => { const excluded = draft.functionExclusions.some(x => x.applicationId === appId && x.permissionId === f.id); return <label key={f.id} className="flex items-start gap-2 break-all text-sm"><input type="checkbox" className="mt-1" aria-label={`排除 ${f.label ?? f.code}`} title={f.code} checked={excluded} onChange={e => update({ functionExclusions: e.target.checked ? [...draft.functionExclusions, { applicationId: appId, permissionId: f.id }] : draft.functionExclusions.filter(x => x.applicationId !== appId || x.permissionId !== f.id) })} /><span>{f.label ?? f.code}</span><code className="ms-auto text-xs text-muted-foreground">{f.code}</code></label> })}</fieldset>
        {draft.functionExclusions.filter(x => x.applicationId === appId).map(f => <div key={f.permissionId} className="rounded-md bg-muted/40 p-2 text-xs"><p className="break-all">已排除：{app?.functions.find(x => x.id === f.permissionId)?.label ?? app?.functions.find(x => x.id === f.permissionId)?.code ?? f.permissionId}</p>{state.sourceStatus.functionExclusions.some(x => x.applicationId === appId && x.permissionId === f.permissionId && x.dormant) && <Badge variant="outline">休眠，限制保留</Badge>}{!app?.functions.some(x => x.id === f.permissionId) && <Button variant="ghost" size="sm" disabled={!editable} onClick={() => update({ functionExclusions: draft.functionExclusions.filter(x => x !== f) })}>恢复此退役功能的继承（需预览）</Button>}</div>)}
      </section>
      <section className="min-w-0 space-y-3 rounded-lg border p-4"><h3 className="font-semibold">个人数据限制</h3>{!app?.native && <p className="text-sm text-muted-foreground">{app?.unsupportedReason ?? "应用不在当前能力目录；保留已存配置，不提供新的数据条件。"}</p>}
        {draft.dataRestrictions.filter(r => r.applicationId === appId).map(r => <section key={`${r.resource}:${r.action}`} className="min-w-0 space-y-3 rounded-md border p-3"><header className="flex flex-wrap items-center justify-between gap-2"><strong className="text-sm">{pairLabel(r.resource, r.action)}</strong><Button variant="ghost" size="sm" disabled={!editable} onClick={() => update({ dataRestrictions: draft.dataRestrictions.filter(x => x !== r) })}>恢复此资源继承</Button></header>
          {state.sourceStatus.dataRestrictions.some(x => x.applicationId === appId && x.resource === r.resource && x.action === r.action && x.dormant) && <Badge variant="outline">无来源 · 休眠，保留配置</Badge>}
          <label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={r.disabled} disabled={!editable || !app?.native} onChange={e => setRestriction({ ...r, disabled: e.target.checked })} />完全关闭此查询接口</label>
          {(["retain", "exclude"] as const).map(kind => <section key={kind} className="space-y-2"><label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={r[kind] !== null} disabled={!editable || !app?.native} onChange={e => setRestriction({ ...r, [kind]: e.target.checked ? { anyOf: [] } : null })} />{kind === "retain" ? "仅保留指定条件（空集拒绝全部）" : "排除指定条件（空集不排除任何对象）"}</label>{r[kind] !== null && <PolicyRules personal rules={[{ resource: r.resource, action: r.action, allow: r[kind]! }]} app={policyCatalog.applications.find(a => a.id === appId)} catalog={policyCatalog} editable={editable && app?.native === true} change={rules => setRestriction({ ...r, [kind]: rules[0]?.allow ?? { anyOf: [] } })} />}</section>)}
        </section>)}
        {app?.native && <label className="block text-sm">新增操作限制 <select className={selectClass} aria-label="新增数据限制" value="" disabled={!editable} onChange={e => { const pair = policyCatalog.applications.find(a => a.id === appId)?.resources.find(r => JSON.stringify([r.resource, r.action]) === e.target.value); if (pair) { const parsed = personalRestrictionSchema.safeParse({ applicationId: appId, resource: pair.resource, action: pair.action, disabled: false, retain: null, exclude: null }); if (parsed.success) setRestriction(parsed.data) } }}><option value="">选择资源操作</option>{policyCatalog.applications.find(a => a.id === appId)?.resources.filter(pair => !draft.dataRestrictions.some(r => r.applicationId === appId && r.resource === pair.resource && r.action === pair.action)).map(pair => <option key={JSON.stringify([pair.resource,pair.action])} value={JSON.stringify([pair.resource,pair.action])}>{pairLabel(pair.resource, pair.action)}</option>)}</select></label>}
      </section>
    </div>
    {editable && <div className="space-y-2"><label className="block text-sm" htmlFor="customization-reason">变更原因</label><Input id="customization-reason" value={op.reason} maxLength={500} onChange={e => op.setReason(e.target.value)} placeholder="说明收缩或恢复继承的原因" /><Button onClick={op.preview} disabled={!op.reason.trim()}>预览完整变更</Button></div>}
    {op.review && <section aria-label="个人收缩变更预览" className="space-y-4 rounded-lg border-2 border-primary/40 p-4"><h3 className="font-semibold">完整快照预览 · {op.review.mayExpand ? "可能恢复 / 增加权限" : "收缩或保持不变"}</h3><p className="text-sm">全部应用将按本次完整集合保存；遗漏项恢复继承。公共角色与岗位配置不会修改。凭证有效至 {new Date(op.review.expiresAt).toLocaleString()}。</p><p className="text-sm">功能排除 {op.review.before.functionExclusions.length} → {op.review.after.functionExclusions.length}；数据限制 {op.review.before.dataRestrictions.length} → {op.review.after.dataRestrictions.length}</p><div className="grid min-w-0 gap-4 lg:grid-cols-2"><EffectiveAuthorization heading="保存前实际结果" applications={op.review.effectiveImpact.before} catalog={catalog} /><EffectiveAuthorization heading="保存后实际结果" applications={op.review.effectiveImpact.after} catalog={catalog} /></div><div className="flex gap-2"><Button variant="outline" disabled={op.busy} onClick={op.cancelReview}>返回修改</Button><Button disabled={!editable || Date.parse(op.review.expiresAt) <= Date.now()} onClick={op.save}>确认保存已预览内容</Button></div></section>}
    {canExplain ? effective.isError ? <ErrorState message={effective.error.message} onRetry={() => effective.refetch()} /> : effective.data ? <EffectiveAuthorization applications={effective.data.applications.filter(a => a.applicationId === appId)} catalog={catalog} /> : <p role="status">正在读取权威有效权限…</p> : <p className="text-sm text-muted-foreground">独立有效权限查询需要 system:effective-authorization:read；可写身份仍通过变更预览核对真实前后结果。</p>}
    {permissions.data?.permissions.includes("system:audit") && <Link to="/system/audit-logs" className="inline-block text-sm underline underline-offset-4">查看权限变更审计{op.review ? "（提交后按成员或操作编号核对）" : ""}</Link>}
  </div>
}
