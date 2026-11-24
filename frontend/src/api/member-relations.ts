import { z } from "zod"
import { api, ApiError } from "@/lib/api"
import { isUuidV7 } from "@/lib/uuid"

const id = z.string().refine(isUuidV7)
const version = z.string().regex(/^[0-9a-f]{64}$/)
const timestamp = z.iso.datetime({ offset: true })
const targetSchema = z.object({ tenantId: id, organizationId: id, membershipId: id })
const base = z.object({ id, status: z.enum(["ENABLED", "DISABLED"]), validFrom: timestamp, validUntil: timestamp.nullable() })
const department = base.extend({ departmentId: id, isPrimary: z.boolean() })
const position = base.extend({ positionId: id, departmentId: id.nullable() })
const role = base.extend({ roleId: id })
const rows = { departments: department, "position-assignments": position, roles: role }
const snapshot = z.object({ departments: z.array(department), positions: z.array(position), roles: z.array(role) })
const option = z.object({ id, name: z.string() })
const departmentOption = option.extend({ parentId: id.nullable(), path: z.array(option).nonempty() })
const summary = z.object({ target: targetSchema, version, canManage: z.boolean(), readOnlyReason: z.string().nullable(),
  limits: z.object({ maxActive: z.number().int().positive(), maxRequestItems: z.number().int().positive() }),
})

export type RelationKind = keyof typeof rows
export type RelationTarget = z.infer<typeof targetSchema>
export type MemberReference = Pick<RelationTarget, "organizationId" | "membershipId">
export type RelationRow = z.infer<typeof department | typeof position | typeof role>
export type RelationSnapshot = z.infer<typeof snapshot>
export type RelationOption = z.infer<typeof option> & Partial<Pick<z.infer<typeof departmentOption>, "path" | "parentId">>
export type RelationState = z.infer<typeof summary> & { items: RelationRow[] }
export interface RelationRequest {
  expectedVersion: string
  operationId: string
  reason: string
  items: RelationRow[]
  endPositionAssignmentIds?: string[]
  previewToken?: string
}
export interface RelationPreview {
  before: RelationSnapshot
  after: RelationSnapshot
  endPositionAssignmentIds: string[]
  request: RelationRequest
  expiresAt: string
}

function expect(condition: unknown): asserts condition {
  if (!condition) throw new ApiError("员工关联响应与当前目标或操作不匹配，请重新读取", "PROTOCOL_ERROR", 502)
}

function decode<T>(schema: z.ZodType<T>, raw: unknown): T {
  const result = schema.safeParse(raw)
  expect(result.success)
  return result.data
}

function sameTarget(actual: RelationTarget, expected: MemberReference & { tenantId?: string }) {
  expect(actual.membershipId === expected.membershipId && actual.organizationId === expected.organizationId
    && (!expected.tenantId || actual.tenantId === expected.tenantId))
}

function resource(kind: RelationKind, target: MemberReference) {
  return `/api/memberships/${id.parse(target.membershipId)}/${kind}`
}

export const memberRelationsApi = {
  async read(kind: RelationKind, target: MemberReference, signal?: AbortSignal): Promise<RelationState> {
    const result = decode(summary.extend({ items: z.array(rows[kind]) }), await api.get<unknown>(resource(kind, target), { signal }))
    sameTarget(result.target, target)
    return result
  },
  async options(kind: RelationKind, target: RelationTarget, signal?: AbortSignal) {
    const params = new URLSearchParams({ ...target, kind: kind === "position-assignments" ? "positions" : kind })
    const result = decode(summary.extend({ records: z.array(kind === "departments" ? departmentOption : option) }),
      await api.get<unknown>(`/api/permission-options?${params}`, { signal }))
    sameTarget(result.target, target)
    return result
  },
  async preview(kind: RelationKind, target: RelationTarget, request: RelationRequest): Promise<RelationPreview> {
    const raw = await api.post<unknown>("/api/permission-previews", { kind, target, request })
    const result = decode(z.object({ target: targetSchema, kind: z.literal(kind), version, before: snapshot, after: snapshot,
      endPositionAssignmentIds: z.array(id), previewToken: z.string().min(1), expiresAt: timestamp,
      request: z.strictObject({ expectedVersion: version, operationId: id, reason: z.string(), items: z.array(rows[kind]),
        endPositionAssignmentIds: z.array(id).optional(), previewToken: z.string().min(1) }),
    }), raw)
    sameTarget(result.target, target)
    expect(result.version === request.expectedVersion && result.request.expectedVersion === request.expectedVersion
      && result.request.operationId === request.operationId && result.previewToken === result.request.previewToken
      && (kind === "departments" ? JSON.stringify(result.request.endPositionAssignmentIds) === JSON.stringify(result.endPositionAssignmentIds)
        : result.request.endPositionAssignmentIds === undefined && result.endPositionAssignmentIds.length === 0))
    // Validate the shape, but send the exact server-normalized request, not a reconstructed draft.
    return { ...result, request: (raw as { request: RelationRequest }).request }
  },
  async save(kind: RelationKind, target: RelationTarget, request: RelationRequest) {
    const raw = await api.put<unknown>(resource(kind, target), request)
    return receipt(kind, target, request.operationId, raw)
  },
  async result(kind: RelationKind, target: RelationTarget, operationId: string) {
    return receipt(kind, target, operationId, await api.get<unknown>(`/api/permission-operations/${id.parse(operationId)}`))
  },
}

function receipt(kind: RelationKind, target: RelationTarget, operationId: string, raw: unknown) {
  const result = decode(summary.extend({ items: z.array(rows[kind]), operationId: id, auditId: z.number().int().positive() }), raw)
  sameTarget(result.target, target)
  expect(result.operationId === operationId)
  return result
}
