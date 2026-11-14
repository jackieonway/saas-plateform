import * as React from "react"
import { usersApi } from "@/api/users"
import {
  accountOperationBlocked, accountOperationCompleted, accountOperationFailure,
  accountOperationInitial, accountOperationRecovering, accountOperationRecoveryFailure,
  accountOperationStarted, readPendingAccountOperation, writePendingAccountOperation,
} from "./account-operation"
import type { AccountOperationAction, AccountOperationState, PendingAccountOperation } from "./account-operation"

interface Snapshot {
  namespace: string | null
  state: AccountOperationState
  pending: PendingAccountOperation | null
}

const storageKey = (namespace: string) => `account-operation:${namespace}`
const changedEvent = "platform-account-operation-change"

function load(namespace: string | null): Snapshot {
  let pending: PendingAccountOperation | null = null
  if (namespace) {
    try { pending = readPendingAccountOperation(window.sessionStorage, storageKey(namespace)) } catch { /* Storage may be disabled. */ }
  }
  return { namespace, pending, state: pending ? {
    phase: "unknown", operationId: pending.operationId,
    message: pending.operationId ? "上次账号操作结果待确认，请查询并恢复原操作"
      : "上次账号操作结果待核验，尚未取得操作编号；请重新读取账号状态并联系管理员核验，避免重复提交",
  } : accountOperationInitial() }
}

function persist(namespace: string, pending: PendingAccountOperation | null): boolean {
  try {
    const saved = writePendingAccountOperation(window.sessionStorage, storageKey(namespace), pending)
    if (saved && typeof window.dispatchEvent === "function") {
      window.dispatchEvent(new CustomEvent(changedEvent, { detail: namespace }))
    }
    return saved
  } catch { return false }
}

/** Only clear the receipt being settled, never a newer operation in the same view. */
function clearPending(namespace: string, expected: PendingAccountOperation): void {
  try {
    const stored = readPendingAccountOperation(window.sessionStorage, storageKey(namespace))
    if (stored?.createdAt === expected.createdAt && stored.action === expected.action
      && stored.targetUserId === expected.targetUserId) persist(namespace, null)
  } catch { /* The confirmed result still clears this mounted view. */ }
}

export function useAccountOperationRecovery(
  namespace: string | null,
  onRecovered: (pending: PendingAccountOperation) => void,
) {
  const [snapshot, setSnapshot] = React.useState<Snapshot>(() => load(namespace))
  const current = React.useRef(snapshot)
  const mounted = React.useRef(true)
  const recovered = React.useRef(onRecovered)
  recovered.current = onRecovered
  // Retire the old scope synchronously, before a callback can submit in a new view.
  if (current.current.namespace !== namespace) {
    current.current = load(namespace)
    setSnapshot(current.current)
  }
  React.useEffect(() => {
    mounted.current = true
    return () => { mounted.current = false }
  }, [])
  React.useEffect(() => {
    if (!namespace || typeof window.addEventListener !== "function") return
    const synchronize = (event: Event) => {
      if (!mounted.current || current.current.namespace !== namespace
        || current.current.state.phase === "submitting" || current.current.state.phase === "recovering") return
      if (event.type === changedEvent && (event as CustomEvent).detail !== namespace) return
      if (event.type === "storage" && (event as StorageEvent).key !== storageKey(namespace)) return
      const next = load(namespace)
      current.current = next
      setSnapshot(next)
    }
    window.addEventListener(changedEvent, synchronize)
    window.addEventListener("storage", synchronize)
    return () => {
      window.removeEventListener(changedEvent, synchronize)
      window.removeEventListener("storage", synchronize)
    }
  }, [namespace])

  const valid = (scope: string | null) => mounted.current && current.current.namespace === scope
  const publish = (next: Snapshot) => {
    if (!valid(next.namespace)) return
    current.current = next
    setSnapshot(next)
  }

  async function run<T>(action: AccountOperationAction, targetUserId: string | null, send: () => Promise<T>): Promise<T> {
    if (!namespace || !valid(namespace)) throw new Error("当前账号管理身份已变化，请重新加载")
    const submitting = accountOperationStarted(current.current.state)
    // A sibling account panel or creation dialog may have accepted an operation
    // after this hook rendered. Recheck shared persistence before any overwrite.
    const shared = load(namespace)
    if (shared.pending) {
      publish(shared)
      throw new Error("另有账号操作尚未确认，请先恢复原操作")
    }
    const pending: PendingAccountOperation = { action, targetUserId, operationId: null, createdAt: Date.now() }
    // Persist before sending, including the interval before an operation ID returns.
    // A page reload must not turn an interrupted mutation into a fresh submission.
    if (!persist(namespace, pending)) {
      const message = "无法保存账号操作恢复记录，请允许当前页面使用会话存储后重试"
      publish({ namespace, pending: null, state: { phase: "failed", operationId: null, message } })
      throw new Error(message)
    }
    publish({ namespace, pending, state: submitting })
    let result: T
    try {
      result = await send()
    } catch (error) {
      const state = accountOperationFailure(error)
      const unresolved = state.phase === "unknown" ? { ...pending, operationId: state.operationId } : null
      if (unresolved) persist(namespace, unresolved)
      else clearPending(namespace, pending)
      publish({ namespace, pending: unresolved, state })
      throw error
    }
    clearPending(namespace, pending)
    if (!valid(namespace)) throw new DOMException("账号管理身份已变化", "AbortError")
    publish({ namespace, pending: null, state: accountOperationCompleted() })
    return result
  }

  async function recover(): Promise<void> {
    if (!namespace || !valid(namespace)) throw new Error("当前账号管理身份已变化，请重新加载")
    const pending = current.current.pending
    const recovering = accountOperationRecovering(current.current.state)
    if (!pending?.operationId || pending.operationId !== recovering.operationId) {
      throw new Error("缺少匹配的原操作编号，请重新读取账号状态并核验结果")
    }
    publish({ namespace, pending, state: recovering })
    let rejected: boolean
    try {
      const status = await usersApi.accountOperation(pending.operationId)
      if (status.operationId?.toLowerCase() !== pending.operationId) throw new Error("原操作查询结果不匹配，请重新核验")
      if (!valid(namespace)) throw new DOMException("账号管理身份已变化", "AbortError")
      rejected = status.state === "REJECTED" || status.state === "ABANDONED"
      if (!rejected) {
        const receipt = await usersApi.recoverAccountOperation(pending.operationId)
        if (!receipt || typeof receipt !== "object" || !("ok" in receipt) || receipt.ok !== true
          || !("operationId" in receipt) || typeof receipt.operationId !== "string"
          || receipt.operationId.toLowerCase() !== pending.operationId) {
          throw new Error("原操作尚未返回有效完成回执，请继续查询")
        }
      }
    } catch (error) {
      const state = accountOperationRecoveryFailure(recovering, error)
      persist(namespace, pending)
      publish({ namespace, pending, state })
      throw error
    }
    clearPending(namespace, pending)
    if (!valid(namespace)) return
    if (rejected) {
      publish({ namespace, pending: null, state: { phase: "failed", operationId: null,
        message: "原账号操作已确认未执行，可重新核对后发起新的操作" } })
      return
    }
    publish({ namespace, pending: null, state: accountOperationCompleted() })
    recovered.current(pending)
  }

  const view = snapshot.namespace === namespace ? snapshot : current.current
  return { state: view.state, pending: view.pending, blocked: accountOperationBlocked(view.state), run, recover }
}
