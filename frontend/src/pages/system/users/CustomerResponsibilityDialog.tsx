import * as React from "react"
import { useQuery } from "@tanstack/react-query"
import { Check, Search, X } from "lucide-react"
import { toast } from "sonner"
import { customerResponsibilityApi } from "@/api/customer-responsibility"
import { membershipsApi, type MembershipRecord } from "@/api/memberships"
import { asPage } from "@/lib/api"
import { useDebounced } from "@/lib/format"
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from "@/components/ui/dialog"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { ErrorState } from "@/components/states"

/** 客户成员的当前负责人维护。负责范围只信任这里写入的受控关联，
 * 不把创建人、处理人或成员本人推断为负责人。 */
export function CustomerResponsibilityDialog({ customer, onClose, onSaved }: {
  customer: MembershipRecord
  onClose: () => void
  onSaved: () => void
}) {
  const state = useQuery({
    queryKey: ["customer-responsibility", customer.id],
    queryFn: ({ signal }) => customerResponsibilityApi.read(customer.id, signal),
    retry: 1,
  })
  const [selected, setSelected] = React.useState<MembershipRecord | null>(null)
  const [keyword, setKeyword] = React.useState("")
  const [reason, setReason] = React.useState("")
  const [busy, setBusy] = React.useState(false)
  const [error, setError] = React.useState<string | null>(null)
  const debounced = useDebounced(keyword.trim(), 250)

  const candidates = useQuery({
    queryKey: ["customer-responsibility-candidates", debounced],
    queryFn: ({ signal }) => asPage<MembershipRecord>(membershipsApi.list({
      memberType: "EMPLOYEE", status: "ENABLED", keyword: debounced, page: 1, size: 20,
    }, signal)),
    enabled: debounced.length >= 2 && !selected,
    retry: 1,
  })

  const current = state.data
  const clearSelection = () => { setSelected(null); setKeyword("") }
  const submit = async (responsibleMembershipId: string | null) => {
    if (!current || busy) return
    if (!reason.trim()) { setError("请填写变更原因"); return }
    setBusy(true); setError(null)
    try {
      await customerResponsibilityApi.change(customer.id, {
        responsibleMembershipId,
        expectedVersion: current.expectedVersion,
        reason,
      })
      toast.success(responsibleMembershipId ? "已更新当前负责人" : "已撤销当前负责人")
      onSaved(); onClose()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : "保存失败，请重新读取后重试")
      void state.refetch()
      clearSelection()
    } finally {
      setBusy(false)
    }
  }

  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose() }}><DialogContent className="sm:max-w-2xl">
    <DialogHeader>
      <DialogTitle>客户当前负责人</DialogTitle>
      <DialogDescription>客户成员：{customer.realName || customer.username} · @{customer.username}。负责范围按当前有效负责人实时求值；转派保留历史，不改写原始业务数据。</DialogDescription>
    </DialogHeader>
    <div className="space-y-4">
      {state.isError ? <ErrorState message={state.error instanceof Error ? state.error.message : "无法读取当前负责人"} onRetry={() => void state.refetch()} /> : !current ? <p role="status">正在读取当前负责人…</p> : <div className="rounded-lg border bg-muted/30 p-3 text-sm">
        <p>当前负责人：<strong>{current.responsibleMembershipId ? "已指定" : "未指定"}</strong></p>
        {current.responsibleMembershipId && <p className="break-all font-mono text-xs" data-testid="current-responsible-id">{current.responsibleMembershipId}</p>}
        <p className="mt-1 text-xs text-muted-foreground">关系版本 {current.expectedVersion}</p>
      </div>}

      <section className="space-y-2">
        <h3 className="text-sm font-medium">指定负责员工</h3>
        <p className="text-xs text-muted-foreground">从当前可管理目录中检索启用状态的员工成员，并核对完整成员 ID 后选择。仅同租户且组织位于客户组织祖先链上的员工可通过服务端校验。</p>
        {selected ? <div className="flex items-start justify-between gap-3 rounded-lg border bg-muted/30 p-3">
          <div className="min-w-0 space-y-1">
            <p className="flex items-center gap-1.5 text-sm font-medium"><Check className="size-3.5 text-emerald-600" />{selected.realName || selected.username} · @{selected.username}</p>
            <p className="break-all font-mono text-xs" data-testid="selected-responsible-id">{selected.id}</p>
          </div>
          <Button type="button" variant="ghost" size="icon" className="size-8" disabled={busy} onClick={clearSelection} aria-label="重新选择负责员工"><X className="size-4" /></Button>
        </div> : <>
          <div className="relative">
            <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input aria-label="检索负责员工" className="pl-9" placeholder="输入用户名或姓名，再选择准确成员" value={keyword} onChange={event => setKeyword(event.target.value)} disabled={busy} />
          </div>
          {candidates.isError && <ErrorState message="负责员工目录加载失败" onRetry={() => void candidates.refetch()} />}
          {debounced.length >= 2 && !candidates.isError && <div className="max-h-44 overflow-y-auto rounded-lg border">
            {candidates.isFetching ? <p className="p-3 text-xs text-muted-foreground">正在检索员工成员…</p> : candidates.data?.records.length ? candidates.data.records.map(member => (
              <button type="button" key={member.id} className="block w-full space-y-1 border-b px-3 py-2.5 text-left last:border-b-0 hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none" disabled={busy} onClick={() => setSelected(member)}>
                <p className="text-sm font-medium">{member.realName || member.username}<span className="ml-2 text-xs font-normal text-muted-foreground">@{member.username}</span></p>
                <p className="break-all font-mono text-[11px] text-muted-foreground">{member.id}</p>
              </button>
            )) : <p className="p-3 text-xs text-muted-foreground">没有匹配的启用员工成员，请调整检索条件。</p>}
          </div>}
        </>}
      </section>

      <label className="block space-y-1 text-sm">
        <span>变更原因 <span className="text-muted-foreground">（写入转派历史，1 至 500 字符）</span></span>
        <Input aria-label="负责人变更原因" value={reason} maxLength={500} onChange={event => setReason(event.target.value)} placeholder="说明本次指定或撤销负责人的原因" disabled={busy || !current} />
      </label>
      {error && <p role="alert" className="rounded-md border border-destructive/40 p-3 text-sm text-destructive">{error}</p>}
      <div className="flex flex-wrap gap-2">
        <Button disabled={!current || busy || !selected || !reason.trim()} onClick={() => selected && void submit(selected.id)}>确认转派</Button>
        <Button variant="outline" disabled={!current || busy || !reason.trim()} onClick={() => void submit(null)}>撤销当前负责人</Button>
        <Button variant="ghost" disabled={busy} onClick={onClose}>取消</Button>
      </div>
    </div>
  </DialogContent></Dialog>
}
