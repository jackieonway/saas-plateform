import { z } from "zod"
import { api, ApiError } from "@/lib/api"
import { isUuidV7 } from "@/lib/uuid"

const id = z.string().refine(isUuidV7)
const version = z.number().int().nonnegative()

/** 当前有效客户负责人。无关联时 responsibleMembershipId/version 均为 null，
 * 首次写入使用 expectedVersion=0；version 是后端 i64 数字，不是哈希修订。 */
const stateSchema = z.object({
  customerMembershipId: id,
  responsibleMembershipId: id.nullable(),
  version: version.nullable(),
})

export interface ResponsibilityState {
  customerMembershipId: string
  responsibleMembershipId: string | null
  /** 无关联时为 0，直接作为 expectedVersion 使用。 */
  expectedVersion: number
}

export interface ResponsibilityChange {
  responsibleMembershipId: string | null
  expectedVersion: number
  reason: string
}

function expect(condition: unknown): asserts condition {
  if (!condition) throw new ApiError("客户负责人响应与请求目标不一致，请重新读取", "PROTOCOL_ERROR", 502)
}

function decode(raw: unknown): z.infer<typeof stateSchema> {
  const result = stateSchema.safeParse(raw)
  expect(result.success)
  return result.data
}

function resource(customerMembershipId: string) {
  return `/api/customer-members/${id.parse(customerMembershipId)}/responsibility`
}

export const customerResponsibilityApi = {
  async read(customerMembershipId: string, signal?: AbortSignal): Promise<ResponsibilityState> {
    const result = decode(await api.get<unknown>(resource(customerMembershipId), { signal }))
    expect(result.customerMembershipId === customerMembershipId)
    return {
      customerMembershipId: result.customerMembershipId,
      responsibleMembershipId: result.responsibleMembershipId,
      expectedVersion: result.version ?? 0,
    }
  },

  async change(customerMembershipId: string, change: ResponsibilityChange): Promise<ResponsibilityState> {
    if (!change.reason.trim() || change.reason.length > 500) throw new Error("变更原因必须为 1 至 500 字符")
    if (!Number.isInteger(change.expectedVersion) || change.expectedVersion < 0) throw new Error("负责人关系版本无效")
    if (change.responsibleMembershipId && !isUuidV7(change.responsibleMembershipId)) throw new Error("负责员工成员 ID 格式无效")
    // 请求体字段与后端 camelCase + deny_unknown_fields 严格一致。
    const result = decode(await api.put<unknown>(resource(customerMembershipId), {
      responsibleMembershipId: change.responsibleMembershipId,
      expectedVersion: change.expectedVersion,
      reason: change.reason.trim(),
    }))
    expect(result.customerMembershipId === customerMembershipId)
    expect(result.responsibleMembershipId === change.responsibleMembershipId)
    expect(result.version === change.expectedVersion + 1)
    return {
      customerMembershipId: result.customerMembershipId,
      responsibleMembershipId: result.responsibleMembershipId,
      expectedVersion: result.version,
    }
  },
}
