import * as React from "react"
import { useAuthStore } from "@/stores/auth"
import { ApiError } from "@/lib/api"
import { isUuidV7, newUuid } from "@/lib/uuid"
import { memberCustomizationsApi, configurationKey, customizationConfiguration, type CustomizationConfiguration, type CustomizationPreview, type CustomizationState, type CustomizationTarget } from "@/api/member-customizations"
import { classifySaveFailure } from "./employee-relations-model"

const message = (e: unknown) => e instanceof Error ? e.message : "请求未完成，请重试读取"
export function useMemberCustomizations(target: CustomizationTarget, onSaved: () => void) {
  const session = useAuthStore(s => s.sessionId), context = useAuthStore(s => s.contextKey), epoch = useAuthStore(s => s.contextEpoch)
  const application = useAuthStore(s => s.currentApplicationId)
  const key = `platform:member-customizations:${JSON.stringify([session, context, target.tenantId, target.organizationId, target.membershipId])}`
  const [state, setState] = React.useState<CustomizationState | null>(null)
  const [draft, setDraft] = React.useState<CustomizationConfiguration | null>(null)
  const [reason, setReason] = React.useState("")
  const [review, setReview] = React.useState<CustomizationPreview | null>(null)
  const [pending, setPending] = React.useState<string | null>(null)
  const [blocked, setBlocked] = React.useState(false)
  const [busy, setBusy] = React.useState(false), [notice, setNotice] = React.useState("")
  const life = React.useRef<AbortController | null>(null), working = React.useRef(false), sequence = React.useRef(0)
  const valid = () => {
    const now = useAuthStore.getState()
    return !!session && !!context && !!life.current && !life.current.signal.aborted && !now.contextSwitching && now.sessionId === session && now.contextKey === context && now.contextEpoch === epoch && now.currentApplicationId === application
  }
  function stored() {
    const raw = sessionStorage.getItem(key)
    if (raw === null) return null
    const entry = JSON.parse(raw) as { operationId?: unknown }
    if (!isUuidV7(entry.operationId)) throw new Error("原操作记录无效；已暂停写入，请检查本会话的恢复记录")
    return entry.operationId as string
  }
  async function reload() {
    const n = ++sequence.current
    const next = await memberCustomizationsApi.read(target, life.current?.signal)
    if (!valid() || n !== sequence.current) return
    setState(next); setDraft(structuredClone(next.configuration)); setReason(""); setReview(null)
  }
  React.useEffect(() => {
    const controller = new AbortController(); life.current = controller
    try { setPending(stored()) } catch (e) { setBlocked(true); setNotice(message(e)) }
    void reload().catch(e => { if (valid()) setNotice(message(e)) })
    return () => controller.abort()
    // The host remounts for session, identity, generation, application and member changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  async function execute(action: () => Promise<void>) {
    if (!valid() || working.current) return
    working.current = true; setBusy(true); setNotice("")
    try { await action() } catch (e) { if (valid()) setNotice(message(e)) }
    finally { working.current = false; if (valid()) setBusy(false) }
  }
  function settled() { const operation = stored(); if (operation) { setPending(operation); throw new Error("保存结果未知，请先查询原操作，不会重发或换编号提交") } if (blocked) throw new Error("恢复记录无效，写入已暂停") }
  return {
    state, draft, reason, review, pending, blocked, busy, notice,
    update: (next: CustomizationConfiguration) => { if (valid() && !working.current && !pending && !blocked) { setDraft(structuredClone(next)); setReview(null) } },
    setReason: (value: string) => { setReason(value); setReview(null) },
    reset: () => { if (!working.current && state) { setDraft(structuredClone(state.configuration)); setReason(""); setReview(null) } },
    cancelReview: () => setReview(null),
    reload: () => execute(reload),
    preview: () => execute(async () => {
      settled(); if (!state?.canManage || !state.capabilities.onlineWrite || !draft) return
      customizationConfiguration.parse(draft)
      if (!reason.trim() || [...reason.trim()].length > 500 || /\p{Cc}/u.test(reason)) throw new Error("请填写1–500字且不含控制字符的变更原因")
      try {
        const next = await memberCustomizationsApi.preview(target, draft, state.version, newUuid(), reason)
        if (valid()) setReview(next)
      } catch (e) { if (valid() && e instanceof ApiError && e.status === 409) await reload(); throw e }
    }),
    save: () => execute(async () => {
      settled(); if (!review || !draft || !state?.canManage) return
      if (Date.parse(review.expiresAt) <= Date.now() || configurationKey(review.after) !== configurationKey(draft) || review.request.reason !== reason.trim()) { setReview(null); throw new Error("预览已过期或草稿已变化，请重新预览") }
      const operation = review.request.operationId
      const payload = JSON.stringify({ operationId: operation })
      sessionStorage.setItem(key, payload)
      const clear = () => { if (sessionStorage.getItem(key) === payload) sessionStorage.removeItem(key) }
      try { await memberCustomizationsApi.save(target, review) }
      catch (e) {
        const failure = classifySaveFailure(e instanceof ApiError ? e.status : undefined)
        if (failure !== "unknown") clear()
        if (!valid()) return
        setReview(null)
        if (failure === "unknown") { setPending(operation); setNotice(`${message(e)}。保存结果未知，请查询原操作。`); return }
        if (failure === "conflict") { await reload(); throw new Error(`${message(e)}。已重新读取，请重新预览`, { cause: e }) }
        throw e
      }
      clear(); if (!valid()) return
      setReview(null); setPending(null); await reload()
      if (valid()) { setNotice("个人收缩已保存；公共角色与岗位策略未修改。"); onSaved() }
    }),
    recover: () => execute(async () => {
      const operation = stored(); if (!operation) return
      try { await memberCustomizationsApi.result(target, operation) }
      catch (e) { if (valid() && e instanceof ApiError && e.status === 404) { setNotice("尚无可读取的成功回执，不代表未执行；保留原编号，不重发。"); return } throw e }
      if (!valid()) return
      if (stored() === operation) sessionStorage.removeItem(key)
      setPending(null); await reload()
      if (valid()) { setNotice("原操作已确认成功。"); onSaved() }
    }),
  }
}
