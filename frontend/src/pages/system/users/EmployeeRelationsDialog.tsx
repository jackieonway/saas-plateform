import * as React from "react"
import { useQuery } from "@tanstack/react-query"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Badge } from "@/components/ui/badge"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Plus, Trash2, ClipboardCheck } from "lucide-react"
import { newUuid } from "@/lib/uuid"
import { memberRelationsApi, type RelationKind, type RelationOption, type RelationRow, type RelationState } from "@/api/member-relations"
import type { MembershipRecord } from "@/api/memberships"
import { draftProblem, isEnded, optionLabel, relationCounts, relationLabels, rowChanges } from "./employee-relations-model"
import { useEmployeeRelations, type RelationAccess } from "./useEmployeeRelations"

const kinds = ["departments", "position-assignments", "roles"] as const
const pickerClass = "border-input bg-background h-9 w-full min-w-0 rounded-md border px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-60"
const emptyOptions: RelationOption[] = []

export function EmployeeRelationsDialog({ member, access, scope, onClose, onSaved }: {
  member: MembershipRecord; access: RelationAccess; scope: string; onClose: () => void; onSaved: () => void
}) {
  const target = { membershipId: member.id, organizationId: member.organizationId }
  const action = useEmployeeRelations(target, access, onSaved)
  const tabs = kinds.filter(kind => access[kind])
  const [tab, setTab] = React.useState<RelationKind>(tabs[0] ?? "departments")
  const options = kinds.map(kind => {
    const state = action.load?.states[kind]
    return { kind, state }
  })
  return <Dialog open onOpenChange={open => { if (!open && !action.busy) onClose() }}>
    <DialogContent className="sm:max-w-4xl" showCloseButton={!action.busy}>
      <DialogHeader>
        <DialogTitle>关系 · {member.realName || member.username}</DialogTitle>
        <DialogDescription>配置当前成员的部门、岗位和角色；保存后按有效期参与权限计算。</DialogDescription>
      </DialogHeader>
      {action.notice && <p role="status" className="rounded-md border bg-muted/40 p-3 text-sm">{action.notice}</p>}
      {action.pending && <section role="alert" className="space-y-2 rounded-md border border-amber-500/40 bg-amber-500/10 p-3 text-sm">
        <p>原{relationLabels[action.pending.kind]}操作结果待确认。只查询结果，不重发保存。</p>
        <p className="break-all font-mono text-xs">操作编号：{action.pending.operationId}</p>
        <Button size="sm" variant="outline" disabled={action.busy} onClick={action.recover}>查询原操作</Button>
      </section>}
      {!action.load && <p role="status" className="py-6 text-sm text-muted-foreground">正在读取员工关联…</p>}
      {action.load && <Tabs value={tab} onValueChange={value => setTab(value as RelationKind)}>
        <TabsList aria-label="关联类别" className="h-auto flex-wrap justify-start">
          {tabs.map(kind => {
            const state = action.load?.states[kind]
            return <TabsTrigger key={kind} value={kind} disabled={action.busy || !!action.review}>{relationLabels[kind]}
              {state && <span className="ml-1 font-mono text-xs">{relationCounts(state.items, action.load!.loadedAt).active}/{state.limits.maxActive}</span>}
            </TabsTrigger>
          })}
        </TabsList>
        {options.filter(({kind}) => access[kind]).map(({ kind, state }) => <TabsContent key={kind} value={kind} forceMount className="mt-4 data-[state=inactive]:hidden">
          {state ? <RelationEditor key={`${state.version}:${action.load!.revision}`} kind={kind} state={state} scope={scope} action={action}
            departments={action.load?.states.departments} positions={action.load?.states["position-assignments"]} />
            : <div className="space-y-2 text-sm"><p role="alert">{action.load?.errors[kind] ?? "关联不可用"}</p><Button variant="outline" size="sm" disabled={action.busy || !!action.review} onClick={action.reload}>重新读取</Button></div>}
        </TabsContent>)}
      </Tabs>}
    </DialogContent>
  </Dialog>
}

type Action = ReturnType<typeof useEmployeeRelations>
function RelationEditor({ kind, state, departments, positions, scope, action }: {
  kind: RelationKind; state: RelationState; departments?: RelationState; positions?: RelationState; scope: string; action: Action
}) {
  const now = action.load!.loadedAt
  const current = state.items.filter(row => !isEnded(row, now))
  const history = state.items.filter(row => isEnded(row, now))
  const [draft, setDraft] = React.useState(current)
  const [reason, setReason] = React.useState("")
  const [addId, setAddId] = React.useState("")
  const [addDepartment, setAddDepartment] = React.useState("")
  const catalog = useQuery({ queryKey: ["employee-relation-options", scope, state.target, kind, state.version],
    enabled: state.canManage, retry: false,
    queryFn: ({ signal }) => memberRelationsApi.options(kind, state.target, signal),
  })
  const departmentCatalog = useQuery({ queryKey: ["employee-relation-options", scope, state.target, "departments", departments?.version],
    enabled: kind === "position-assignments" && !!departments?.canManage, retry: false,
    queryFn: ({ signal }) => memberRelationsApi.options("departments", state.target, signal),
  })
  const positionCatalog = useQuery({ queryKey: ["employee-relation-options", scope, state.target, "position-assignments", positions?.version],
    enabled: kind === "departments" && !!positions?.canManage, retry: false,
    queryFn: ({ signal }) => memberRelationsApi.options("position-assignments", state.target, signal),
  })
  const options = catalog.data?.records ?? emptyOptions
  const deptOptions = kind === "departments" ? options : departmentCatalog.data?.records ?? emptyOptions
  const posOptions = kind === "position-assignments" ? options : positionCatalog.data?.records ?? emptyOptions
  const find = (choices: RelationOption[], id: string) => {
    const option = choices.find(row => row.id === id)
    return option ? optionLabel(option) : id
  }
  const label = (row: RelationRow) => "positionId" in row ? `${find(posOptions, row.positionId)} · ${row.departmentId ? find(deptOptions, row.departmentId) : "组织级任职"}`
    : "roleId" in row ? find(options, row.roleId) : find(deptOptions, row.departmentId)
  const assignableDepartments = new Set(departments?.items.flatMap(row => "isPrimary" in row && row.status === "ENABLED" && !isEnded(row, now) ? [row.departmentId] : []))
  const preview = action.review?.kind === kind ? action.review.preview : null
  const stopped = action.busy || !!action.pending || !!action.review || !state.canManage
  const catalogChanged = !!catalog.data && catalog.data.version !== state.version
  const counts = relationCounts(draft, now)
  const changed = JSON.stringify(draft) !== JSON.stringify(current)
  const problem = draftProblem(draft, reason, state.limits.maxRequestItems)
  const update = (id: string, change: Partial<Pick<RelationRow, "status" | "validFrom" | "validUntil">> & { isPrimary?: boolean }) => setDraft(rows => rows.map(row => row.id === id ? { ...row, ...change } : row))
  const add = () => {
    if (!options.some(option => option.id === addId)) return
    const base = { id: newUuid(), status: "ENABLED" as const, validFrom: new Date(now).toISOString(), validUntil: null }
    const item = kind === "departments" ? { ...base, departmentId: addId, isPrimary: false }
      : kind === "roles" ? { ...base, roleId: addId } : { ...base, positionId: addId, departmentId: addDepartment || null }
    setDraft(rows => [...rows, item])
    setAddId("")
  }
  const reviewChanges = preview ? rowChanges(preview.before, preview.after, kind) : []
  return <section className="space-y-4" aria-label={`${relationLabels[kind]}配置`}>
    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border bg-muted/35 px-4 py-3">
      <div><h3 className="font-semibold">{relationLabels[kind]}配置</h3><p className="text-xs text-muted-foreground">当前有效 {counts.active}/{state.limits.maxActive} · 排期峰值 {counts.peak}/{state.limits.maxActive}</p></div>
      <Badge variant={counts.peak > state.limits.maxActive ? "destructive" : "outline"}>{state.canManage ? "按成员整组保存" : "只读"}</Badge>
    </div>
    {counts.peak > state.limits.maxActive && <p role="alert" className="text-sm text-destructive">第 {state.limits.maxActive + 1} 条超出同时有效上限；请调整有效期或停用。最终以服务端预览为准。</p>}
    {!state.canManage && <p className="text-sm text-muted-foreground">{state.readOnlyReason ?? "当前身份只能读取，不能保存。"}</p>}
    {catalog.isError && <p role="alert" className="text-sm text-destructive">候选目录：{catalog.error.message}</p>}
    {catalogChanged && <p role="alert" className="text-sm text-destructive">目录或关联版本已变化，请重新读取后再编辑。</p>}
    <p className="text-xs text-muted-foreground">有效期含开始、不含结束。时间使用带时区的 RFC3339 格式，例如 2026-11-18T09:00:00+08:00；结束留空表示长期。</p>
    <fieldset disabled={stopped || catalogChanged} className="min-w-0 space-y-3">
      {draft.length === 0 && <p className="rounded-lg border border-dashed p-4 text-sm text-muted-foreground">没有当前或排期的{relationLabels[kind]}。</p>}
      {draft.map((row, index) => <fieldset key={row.id} className="min-w-0 space-y-3 rounded-lg border px-3 pb-3">
        <legend className="max-w-full break-all px-1 text-sm font-medium">{index + 1}. {label(row)}</legend>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="space-y-1 text-xs">开始时间<Input value={row.validFrom} onChange={e => update(row.id, { validFrom: e.target.value })} /></label>
          <label className="space-y-1 text-xs">结束时间<Input value={row.validUntil ?? ""} onChange={e => update(row.id, { validUntil: e.target.value || null })} /></label>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-3 text-sm">
            <label className="flex items-center gap-1.5"><input type="checkbox" checked={row.status === "ENABLED"} onChange={e => update(row.id, { status: e.target.checked ? "ENABLED" : "DISABLED" })} />启用</label>
            {"isPrimary" in row && <label className="flex items-center gap-1.5"><input type="checkbox" checked={row.isPrimary} onChange={e => update(row.id, { isPrimary: e.target.checked })} />主部门</label>}
          </div>
          {state.canManage && <Button type="button" size="sm" variant="ghost" onClick={() => setDraft(items => items.filter(item => item.id !== row.id))}><Trash2 className="size-4" />移除</Button>}
        </div>
      </fieldset>)}
      {state.canManage && <div className="flex flex-wrap items-end gap-2 rounded-lg border border-dashed p-3">
        <label className="min-w-40 flex-1 space-y-1 text-xs">选择{kind === "position-assignments" ? "岗位" : relationLabels[kind]}
          <select className={pickerClass} value={addId} onChange={e => setAddId(e.target.value)}><option value="">{catalog.isPending ? "读取候选…" : "请选择"}</option>
            {options.map(option => <option key={option.id} value={option.id}>{optionLabel(option)}</option>)}</select>
        </label>
        {kind === "position-assignments" && <label className="min-w-40 flex-1 space-y-1 text-xs">任职部门
          <select className={pickerClass} value={addDepartment} onChange={e => setAddDepartment(e.target.value)}><option value="">组织级任职（无部门）</option>
            {deptOptions.filter(option => assignableDepartments.has(option.id)).map(option => <option key={option.id} value={option.id}>{optionLabel(option)}</option>)}</select>
        </label>}
        <Button type="button" variant="outline" disabled={!addId || draft.length >= state.limits.maxRequestItems} onClick={add}><Plus className="size-4" />添加</Button>
      </div>}
    </fieldset>
    {history.length > 0 && <details className="rounded-lg border p-3 text-sm"><summary className="cursor-pointer">已结束记录（{history.length}）</summary><ul className="mt-2 space-y-1 text-xs text-muted-foreground">{history.map(row => <li className="break-all" key={row.id}>{label(row)} · {row.validFrom} → {row.validUntil}</li>)}</ul></details>}
    {state.canManage && !preview && <div className="space-y-2 border-t pt-4">
      <label className="block space-y-1 text-sm">变更原因<Input value={reason} onChange={e => setReason(e.target.value)} disabled={stopped} maxLength={1000} /></label>
      {kind === "departments" && <p className="text-xs text-muted-foreground">移除或缩短部门可能同时结束、取消或缩短依赖任职。请在预览中逐条核对。</p>}
      {changed && problem && <p className="text-xs text-muted-foreground">{problem}</p>}
      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="outline" disabled={action.busy} onClick={action.reload}>重新读取</Button>
        <Button disabled={stopped || catalogChanged || !changed || !!problem} onClick={() => action.preview(kind, state, draft, reason)}><ClipboardCheck className="size-4" />预览变更</Button>
      </div>
    </div>}
    {preview && <section aria-label="保存预览" className="space-y-3 rounded-lg border border-primary/30 bg-primary/5 p-4">
      <h4 className="font-semibold">确认整组变更</h4>
      <p className="text-sm text-muted-foreground">变更原因：{preview.request.reason}</p>
      {reviewChanges.length ? <ul className="space-y-1 text-sm">{reviewChanges.map(({ previous, row }) => <li key={row.id} className="break-all">
        {current.some(item => item.id === row.id) && !draft.some(item => item.id === row.id) ? "移除" : previous ? "调整" : "新增"} · {label(row)}
        {previous && <span className="block text-xs text-muted-foreground">原配置：{describe(previous)}</span>}
        <span className="block text-xs">保存后：{describe(row)}</span>
      </li>)}</ul> : <p className="text-sm">此组没有实际变化。</p>}
      {preview.endPositionAssignmentIds.length > 0 && <div className="space-y-1 border-t border-amber-500/40 pt-3 text-sm" role="status">
        <h5 className="font-semibold">受影响任职（{preview.endPositionAssignmentIds.length}）</h5>
        <ul className="space-y-1">{rowChanges(preview.before, preview.after, "position-assignments")
          .filter(({ row }) => preview.endPositionAssignmentIds.includes(row.id)).map(({ previous, row }) => <li key={row.id} className="break-all">
            {row.status === "DISABLED" ? "取消排期" : isEnded(row, Date.now()) ? "结束任职" : "缩短任职"} · {label(row)}
            {previous && <span className="block text-xs text-muted-foreground">原配置：{describe(previous)}</span>}
            <span className="block text-xs">保存后：{describe(row)}</span>
          </li>)}</ul>
      </div>}
      <div className="flex flex-wrap justify-end gap-2"><Button variant="outline" disabled={action.busy} onClick={action.cancelReview}>返回修改</Button><Button disabled={action.busy} onClick={action.save}>{action.busy ? "处理中…" : "确认保存"}</Button></div>
    </section>}
  </section>
}

function describe(row: RelationRow) {
  return `${row.status === "ENABLED" ? "启用" : "停用"}${"isPrimary" in row && row.isPrimary ? " · 主部门" : ""} · ${row.validFrom} → ${row.validUntil ?? "长期"}`
}
