import { useState } from "react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import type { PolicyImpact, PolicyIntent } from "@/api/data-policies"
import { intentKey, type usePolicyOperation } from "./usePolicyOperation"

type Operation = ReturnType<typeof usePolicyOperation>
const labels = { create:"创建草稿", draft:"保存草稿", publish:"发布草稿", status:"确认启停", links:"保存岗位关联" }
export function Impact({ value }: { value: PolicyImpact }) {
  return <dl className="grid gap-2 text-sm"><div><dt className="font-medium">引用岗位（{value.positionIds.length}）</dt><dd>{value.positions.map(p=>p.name).join("、") || "无"}</dd></div><div><dt className="font-medium">关联成员（含历史及排期）</dt><dd>{value.memberCount}{value.memberCountTruncated ? " 以上" : " 人"}</dd></div></dl>
}
export function OperationNotice({ op }: { op: Operation }) {
  return <>{op.message && <p role="status" className="rounded-md border bg-muted/40 px-3 py-2 text-sm">{op.message}</p>}{op.pending && <div role="alert" className="space-y-2 rounded-md border border-amber-600/40 bg-amber-500/10 p-3 text-sm"><p>存在待确认的提交。查询成功回执后才可继续写入。</p><p className="break-all font-mono text-xs">{op.pending.operationId}</p><Button size="sm" variant="outline" disabled={op.busy} onClick={op.recover}>查询原操作</Button></div>}</>
}
export function PolicyConfirm({ op, intent, orgPath, blocked, summary }: { op: Operation; intent: PolicyIntent; orgPath: string; blocked?: boolean; summary?: React.ReactNode }) {
  const [reason, setReason] = useState("")
  const review = op.review?.fingerprint === intentKey(intent) ? op.review.value : null
  const disabled = !!blocked || op.busy || !!op.pending
  return <section className="space-y-3 rounded-lg border bg-muted/25 p-4" aria-label="变更确认">
    <label className="block space-y-1 text-sm">变更原因<Input value={reason} disabled={disabled} maxLength={1000} onChange={e=>{setReason(e.target.value);op.clearReview()}} /></label>
    {review ? <div className="space-y-3 border-t pt-3"><h3 className="font-semibold">确认 · {labels[intent.kind]}{intent.kind === "publish" && ` v${intent.body.draftVersion}`}</h3>
      {summary}<Impact value={review.impact} /><p className="text-sm text-muted-foreground">归属硬边界：组织业务数据 · {orgPath}。条件仍受组织、租户及应用授予的上限约束；发布和关联不会修改这些上限。此预览不计算实际可见记录或裁剪后人数。</p>
      <div className="flex flex-wrap justify-end gap-2"><Button variant="outline" disabled={op.busy} onClick={op.clearReview}>取消预览</Button><Button disabled={disabled} onClick={()=>op.save(intent)}>{labels[intent.kind]}</Button></div>
    </div> : <div className="flex justify-end"><Button disabled={disabled || !reason.trim()} onClick={()=>op.preview(intent,reason)}>预览变更</Button></div>}
  </section>
}
