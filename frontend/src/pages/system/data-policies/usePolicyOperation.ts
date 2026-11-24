import { useEffect, useRef, useState } from "react"
import { dataPoliciesApi, isPolicyKind, type PolicyIntent, type PolicyPreview } from "@/api/data-policies"
import { ApiError } from "@/lib/api"
import { isUuidV7, newUuid } from "@/lib/uuid"
import { useAuthStore } from "@/stores/auth"

export function policyScope() {
  const s = useAuthStore.getState()
  return JSON.stringify([s.sessionId, s.contextKey, s.contextEpoch])
}
export function usePolicyScope() {
  return useAuthStore(s => JSON.stringify([s.sessionId, s.contextKey, s.contextEpoch]))
}
export const intentKey = (intent: PolicyIntent) => JSON.stringify(intent)
type Pending = { operationId: string; kind: PolicyIntent["kind"]; target: string }
function pendingAt(key: string): Pending | null {
  const raw = sessionStorage.getItem(key)
  if (!raw) return null
  const p = JSON.parse(raw) as Pending
  if (!isUuidV7(p?.operationId) || !isUuidV7(p?.target) || !isPolicyKind(p?.kind)) throw new Error("操作恢复记录无效，已暂停写入")
  return p
}
export function usePolicyOperation(scope: string, org: string, refresh: () => Promise<unknown>) {
  const key = `platform:data-policy:${JSON.stringify([JSON.parse(scope).slice(0, 2), org])}`
  const [pending, setPending] = useState<Pending | null>(null)
  const [review, setReview] = useState<{ value: PolicyPreview; fingerprint: string } | null>(null)
  const [message, setMessage] = useState("")
  const [busy, setBusy] = useState(false)
  const running = useRef(false), alive = useRef(false)
  useEffect(() => {
    alive.current = true
    try { setPending(pendingAt(key)) } catch (e) { setMessage(String(e)) }
    return () => { alive.current = false }
  }, [key])
  const valid = () => alive.current && policyScope() === scope && !useAuthStore.getState().contextSwitching
  const show = (text: string) => { if (valid()) setMessage(text) }
  const exclusive = async (work: () => Promise<void>) => {
    if (running.current || !valid()) return
    running.current = true; setBusy(true); setMessage("")
    try { await work() } catch (error) {
      if (!valid()) return
      if (error instanceof ApiError && error.status === 409) { setReview(null); await refresh(); show(`${error.message}。请核对当前状态后重新预览。`) }
      else show(error instanceof Error ? error.message : "操作未完成")
    } finally { running.current = false; if (valid()) setBusy(false) }
  }
  const ensureSettled = () => {
    const p = pendingAt(key)
    if (p) { setPending(p); throw new Error("请先查询原操作结果") }
  }
  const completed = async () => { if (valid()) { setPending(null); setReview(null); await refresh(); show("操作已确认，已重新读取配置。") } }
  return {
    pending, review, busy, message,
    clearReview: () => setReview(null),
    preview: (intent: PolicyIntent, reason: string) => exclusive(async () => {
      ensureSettled(); setReview(null)
      if (!reason.trim() || [...reason.trim()].length > 500 || /\p{Cc}/u.test(reason)) throw new Error("请填写 1–500 字且不含控制字符的原因")
      const fingerprint = intentKey(intent)
      const value = await dataPoliciesApi.preview(intent, reason.trim(), newUuid())
      if (valid()) setReview({ value, fingerprint })
    }),
    save: (intent: PolicyIntent) => exclusive(async () => {
      if (!review || review.fingerprint !== intentKey(intent)) throw new Error("配置已变动，请重新预览")
      if (Date.parse(review.value.expiresAt) <= Date.now()) { setReview(null); throw new Error("预览已过期，请重新预览") }
      ensureSettled()
      const operation = { kind: intent.kind, target: intent.target, operationId: String(review.value.request.operationId) }
      const payload = JSON.stringify(operation)
      sessionStorage.setItem(key, payload)
      const clear = () => { if (sessionStorage.getItem(key) === payload) sessionStorage.removeItem(key) }
      try { await dataPoliciesApi.save(review.value) } catch (error) {
        if (error instanceof ApiError && [400, 403, 404, 409, 413, 422].includes(error.status)) { clear(); throw error }
        if (valid()) { setPending(operation); setReview(null); show("提交结果未知。请查询原操作，页面不会重发。") }
        return
      }
      clear(); await completed()
    }),
    recover: () => exclusive(async () => {
      const p = pendingAt(key)
      if (!p) { setPending(null); return }
      try { await dataPoliciesApi.result(p.operationId, p.kind, p.target) } catch (error) {
        if (error instanceof ApiError && error.status === 404) { show("暂无可读取的成功回执，不代表操作未执行。保留编号，稍后可重新查询。"); return }
        throw error
      }
      if (pendingAt(key)?.operationId === p.operationId) sessionStorage.removeItem(key)
      await completed()
    }),
  }
}
