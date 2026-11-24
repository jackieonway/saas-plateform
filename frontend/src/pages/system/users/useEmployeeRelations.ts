import * as React from "react"
import { memberRelationsApi, type MemberReference, type RelationKind, type RelationPreview, type RelationRow, type RelationState } from "@/api/member-relations"
import { ApiError } from "@/lib/api"
import { isUuidV7, newUuid } from "@/lib/uuid"
import { useAuthStore } from "@/stores/auth"
import { classifySaveFailure, draftProblem, isEnded } from "./employee-relations-model"

const kinds = ["departments", "position-assignments", "roles"] as const
export type RelationAccess = Record<RelationKind, boolean>
export type RelationLoad = { states: Partial<Record<RelationKind, RelationState>>; errors: Partial<Record<RelationKind, string>>; loadedAt: number; revision: number }
type Pending = { kind: RelationKind; operationId: string }
const message = (error: unknown) => error instanceof Error ? error.message : "员工关联请求未完成"

function readPending(key: string): Pending | null {
  const raw = sessionStorage.getItem(key)
  if (raw === null) return null
  const value = JSON.parse(raw) as Pending
  if (!kinds.includes(value?.kind) || !isUuidV7(value?.operationId)) throw new Error("原操作恢复记录无效，已暂停写入")
  return value
}

export function useEmployeeRelations(target: MemberReference, access: RelationAccess, saved: () => void) {
  const sessionId = useAuthStore(state => state.sessionId)
  const contextKey = useAuthStore(state => state.contextKey)
  const contextEpoch = useAuthStore(state => state.contextEpoch)
  const storageKey = `platform:employee-relations:${JSON.stringify([sessionId, contextKey, target.organizationId, target.membershipId])}`
  const [load, setLoad] = React.useState<RelationLoad | null>(null)
  const [pending, setPending] = React.useState<Pending | null>(null)
  const [review, setReview] = React.useState<{ kind: RelationKind; preview: RelationPreview } | null>(null)
  const [notice, setNotice] = React.useState("")
  const [busy, setBusy] = React.useState(false)
  const work = React.useRef(false)
  const revision = React.useRef(0)
  const lifetime = React.useRef<AbortController | null>(null)
  const valid = () => {
    const current = useAuthStore.getState()
    return !!sessionId && !!contextKey && !!lifetime.current && !lifetime.current.signal.aborted && !current.contextSwitching
      && current.sessionId === sessionId && current.contextKey === contextKey && current.contextEpoch === contextEpoch
  }

  async function reload(signal = lifetime.current?.signal) {
    const results = await Promise.all(kinds.filter(kind => access[kind]).map(async kind => {
      try { return { kind, state: await memberRelationsApi.read(kind, target, signal) } }
      catch (error) { return { kind, error: message(error) } }
    }))
    if (!valid() || signal?.aborted) return
    const result: RelationLoad = { states: {}, errors: {}, loadedAt: Date.now(), revision: ++revision.current }
    for (const item of results) {
      if (item.state) result.states[item.kind] = item.state
      else if (item.error) result.errors[item.kind] = item.error
    }
    setLoad(result)
  }

  React.useEffect(() => {
    const controller = new AbortController()
    lifetime.current = controller
    try { setPending(readPending(storageKey)) }
    catch (error) { setNotice(message(error)) }
    void reload(controller.signal)
    return () => controller.abort()
    // The caller remounts this editor for every session, identity, target or access boundary.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  async function execute(action: () => Promise<void>) {
    if (!valid() || work.current) return
    work.current = true
    setBusy(true)
    setNotice("")
    try { await action() }
    catch (error) { if (valid()) setNotice(message(error)) }
    finally { work.current = false; if (valid()) setBusy(false) }
  }

  function requireSettled() {
    const existing = readPending(storageKey)
    if (existing) {
      setPending(existing)
      throw new Error("原操作结果尚未确认，请先查询原操作")
    }
  }

  async function conflict(error: ApiError) {
    setReview(null)
    await reload()
    if (valid()) setNotice(`${error.message}。已重新读取，请核对最新配置后重新预览。`)
  }

  return {
    load, pending, review, notice, busy,
    reload: () => execute(async () => { setReview(null); await reload() }),
    cancelReview: () => setReview(null),
    preview: (kind: RelationKind, state: RelationState, draft: RelationRow[], reason: string) => execute(async () => {
      requireSettled()
      if (!state.canManage) return
      const problem = draftProblem(draft, reason, state.limits.maxRequestItems)
      if (problem) throw new Error(problem)
      if (draft.some(row => isEnded(row) && !state.items.some(old => old.id === row.id && old.validUntil === row.validUntil))) {
        throw new Error("结束时间已过去。若要立即结束当前关联，请使用移除。")
      }
      try {
        const preview = await memberRelationsApi.preview(kind, state.target, {
          items: draft.filter(row => !isEnded(row)), expectedVersion: state.version, operationId: newUuid(), reason: reason.trim(),
          ...(kind === "departments" ? { endPositionAssignmentIds: [] } : {}),
        })
        if (valid()) setReview({ kind, preview })
      } catch (error) {
        if (valid() && error instanceof ApiError && error.status === 409) await conflict(error)
        else throw error
      }
    }),
    save: () => execute(async () => {
      if (!review) return
      const { kind, preview } = review
      const state = load?.states[kind]
      if (!state?.canManage) return
      if (Date.parse(preview.expiresAt) <= Date.now()) {
        setReview(null)
        await reload()
        throw new Error("预览已过期，请重新核对并预览。")
      }
      requireSettled()
      const operation: Pending = { kind, operationId: preview.request.operationId }
      const payload = JSON.stringify(operation)
      // The ID is persisted before sending; no token, draft, or reason is stored.
      sessionStorage.setItem(storageKey, payload)
      const clear = () => { if (sessionStorage.getItem(storageKey) === payload) sessionStorage.removeItem(storageKey) }
      try { await memberRelationsApi.save(kind, state.target, preview.request) }
      catch (error) {
        const outcome = classifySaveFailure(error instanceof ApiError ? error.status : undefined)
        if (outcome !== "unknown") clear()
        if (!valid()) return
        setReview(null)
        if (outcome === "conflict" && error instanceof ApiError) await conflict(error)
        else if (outcome === "unknown") {
          setPending(operation)
          setNotice(`${message(error)}。保存结果未知，请查询原操作，不会自动重发。`)
        } else throw error
        return
      }
      clear()
      if (!valid()) return
      setReview(null)
      await reload()
      if (valid()) { setNotice("保存成功；如有读取失败，请重新读取对应类别。"); saved() }
    }),
    recover: () => execute(async () => {
      const operation = readPending(storageKey)
      if (!operation) { setPending(null); await reload(); return }
      try {
        // Re-confirm the exact tenant and target even after a page reload.
        const state = await memberRelationsApi.read(operation.kind, target)
        if (!valid()) return
        await memberRelationsApi.result(operation.kind, state.target, operation.operationId)
      } catch (error) {
        if (valid() && error instanceof ApiError && error.status === 404) {
          await reload()
          if (valid()) setNotice("尚无可读取的原操作成功记录。已重读当前配置；这不代表原操作未执行，不会重发。")
          return
        }
        throw error
      }
      if (!valid()) return
      if (readPending(storageKey)?.operationId === operation.operationId) sessionStorage.removeItem(storageKey)
      setPending(null)
      await reload()
      if (valid()) { setNotice("原操作已确认成功；如有读取失败，请重新读取对应类别。"); saved() }
    }),
  }
}
