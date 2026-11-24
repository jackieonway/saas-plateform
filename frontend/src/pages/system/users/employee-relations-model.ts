import type { RelationKind, RelationOption, RelationRow, RelationSnapshot } from "@/api/member-relations"

export const relationLabels = { departments: "所属部门", "position-assignments": "任职", roles: "角色" }
export const relationGroups = { departments: "departments", "position-assignments": "positions", roles: "roles" } as const
const explicitTime = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.(\d{1,6}))?(?:Z|[+-]\d{2}:\d{2})$/

// Preserve backend microsecond precision when comparing half-open boundaries.
export function instant(value: string): number {
  const match = explicitTime.exec(value)
  if (!match) return NaN
  const parsed = Date.parse(value.replace(/\.\d+/, ""))
  return parsed * 1000 + Number((match[1] ?? "").padEnd(6, "0"))
}

export function isEnded(row: RelationRow, now = Date.now()) {
  return row.validUntil !== null && instant(row.validUntil) <= now * 1000
}

export function relationCounts(rows: RelationRow[], now: number) {
  let active = 0
  const events = new Map<number, number>()
  for (const row of rows) {
    if (row.status !== "ENABLED" || isEnded(row, now)) continue
    const start = instant(row.validFrom)
    const end = row.validUntil === null ? Infinity : instant(row.validUntil)
    if (!Number.isFinite(start) || !(end > start)) continue
    if (start <= now * 1000) active++
    else events.set(start, (events.get(start) ?? 0) + 1)
    if (end < Infinity) events.set(end, (events.get(end) ?? 0) - 1)
  }
  let count = active, peak = active
  for (const time of [...events.keys()].sort((a, b) => a - b)) {
    count += events.get(time) ?? 0
    peak = Math.max(count, peak)
  }
  return { active, peak }
}

export function draftProblem(rows: RelationRow[], reason: string, maxItems: number) {
  if (rows.length > maxItems) return `单次请求最多 ${maxItems} 条配置`
  if (rows.some(row => !Number.isFinite(instant(row.validFrom))
    || (row.validUntil !== null && !(instant(row.validUntil) > instant(row.validFrom))))) return "有效期须包含时区，结束时间须晚于开始时间。"
  if (!reason.trim() || [...reason.trim()].length > 500 || /\p{Cc}/u.test(reason)) return "请填写 1–500 字且不含控制字符的变更原因。"
  return null
}

export function optionLabel(option: RelationOption) {
  return option.path?.map(node => node.name).join(" / ") ?? option.name
}

export function rowChanges(before: RelationSnapshot, after: RelationSnapshot, kind: RelationKind) {
  const group = relationGroups[kind]
  const old = new Map(before[group].map(row => [row.id, row]))
  return after[group].flatMap(row => {
    const previous = old.get(row.id)
    const changed = !previous || Object.entries(row).some(([key, value]) => Reflect.get(previous, key) !== value)
    return changed ? [{ previous, row }] : []
  })
}

export function classifySaveFailure(status?: number) {
  if (status === 409) return "conflict"
  // Only explicit domain/client rejections settle an operation. Missing or unexpected receipts do not.
  return status !== undefined && [400, 401, 403, 404, 413, 422].includes(status) ? "rejected" : "unknown"
}
