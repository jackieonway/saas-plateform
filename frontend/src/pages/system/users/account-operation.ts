import { isUuidV7 } from "@/lib/uuid"

export type AccountOperationPhase = "idle" | "submitting" | "unknown" | "recovering" | "failed" | "completed"

export interface AccountOperationState {
  phase: AccountOperationPhase
  operationId: string | null
  message: string
}

export interface AccountOperationError {
  operationId: string | null
  unknown: boolean
  message: string
}

/** A receipt lookup failure cannot establish that the original mutation failed. */
export function extractAccountOperation(error: unknown): AccountOperationError {
  const source = error !== null && typeof error === "object" ? error as Record<string, unknown> : {}
  const message = typeof source.message === "string" && source.message.trim()
    ? source.message : "账号操作未完成，请重新核验结果"
  const messageId = message.match(/操作编号\s*[:：]?\s*([0-9a-f-]{36})(?![0-9a-f-])/i)?.[1]
  const candidate = isUuidV7(source.operationId) ? source.operationId : messageId
  const operationId = isUuidV7(candidate) ? candidate.toLowerCase() : null
  const status = typeof source.status === "number" ? source.status : undefined
  // A transport interruption or failed server response can occur after commit.
  // Only an explicit client rejection without an accepted operation is final.
  const unknown = operationId !== null || status === undefined || status === 0 || status >= 500
    || /结果未知|结果待确认|结果尚未持久确认|后续工作待恢复/.test(message)
  return { operationId, unknown, message }
}

export function accountOperationInitial(): AccountOperationState {
  return { phase: "idle", operationId: null, message: "" }
}

export function accountOperationBlocked(state: AccountOperationState): boolean {
  return state.phase === "submitting" || state.phase === "unknown" || state.phase === "recovering"
}

export function accountOperationStarted(state: AccountOperationState): AccountOperationState {
  if (accountOperationBlocked(state)) throw new Error("上一项账号操作尚未确认，请先恢复原操作")
  return { phase: "submitting", operationId: null, message: "" }
}

export function accountOperationFailure(error: unknown): AccountOperationState {
  const failure = extractAccountOperation(error)
  return { phase: failure.unknown ? "unknown" : "failed", operationId: failure.operationId, message: failure.message }
}

export function accountOperationRecovering(state: AccountOperationState): AccountOperationState {
  if (state.phase !== "unknown" || !state.operationId) {
    throw new Error("缺少可查询的原操作编号，请先重新读取账号状态并核验结果")
  }
  return { ...state, phase: "recovering" }
}

export function accountOperationRecoveryFailure(state: AccountOperationState, error: unknown): AccountOperationState {
  const failure = extractAccountOperation(error)
  return { phase: "unknown", operationId: state.operationId, message: failure.message }
}

/** Call only for the original mutation's success or a confirmed recovery receipt. */
export function accountOperationCompleted(): AccountOperationState {
  return { phase: "completed", operationId: null, message: "账号操作已完成" }
}

export type AccountOperationAction = "CREATE" | "UPDATE_PROFILE" | "SET_STATUS" | "RETIRE" | "RESET_PASSWORD" | "BATCH_STATUS"

export interface PendingAccountOperation {
  action: AccountOperationAction
  targetUserId: string | null
  operationId: string | null
  createdAt: number
}

const actions = new Set<AccountOperationAction>(["CREATE", "UPDATE_PROFILE", "SET_STATUS", "RETIRE", "RESET_PASSWORD", "BATCH_STATUS"])
type AccountOperationStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">

function pendingRecord(value: unknown): PendingAccountOperation | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null
  const row = value as Record<string, unknown>
  if (!actions.has(row.action as AccountOperationAction)
    || (row.targetUserId !== null && !isUuidV7(row.targetUserId))
    || (row.operationId !== null && !isUuidV7(row.operationId))
    || !Number.isSafeInteger(row.createdAt) || (row.createdAt as number) <= 0) return null
  // Whitelist safe metadata: never retain a password, payload, receipt or error.
  return { action: row.action as AccountOperationAction,
    targetUserId: typeof row.targetUserId === "string" ? row.targetUserId.toLowerCase() : null,
    operationId: typeof row.operationId === "string" ? row.operationId.toLowerCase() : null,
    createdAt: row.createdAt as number }
}

/** Storage failure leaves the caller's in-memory blocking state authoritative. */
export function writePendingAccountOperation(storage: AccountOperationStorage, key: string, pending: PendingAccountOperation | null): boolean {
  try {
    if (pending === null) storage.removeItem(key)
    else {
      const safe = pendingRecord(pending)
      if (!safe) return false
      storage.setItem(key, JSON.stringify(safe))
    }
    return true
  } catch { return false }
}

export function readPendingAccountOperation(storage: AccountOperationStorage, key: string): PendingAccountOperation | null {
  try {
    const raw = storage.getItem(key)
    return raw === null ? null : pendingRecord(JSON.parse(raw))
  } catch { return null }
}
