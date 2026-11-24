import { z } from "zod"
import { api, ApiError } from "@/lib/api"
import { isUuidV7 } from "@/lib/uuid"
import { policyAllowSchema } from "./data-policies"

const id = z.string().refine(isUuidV7)
const version = z.string().regex(/^[0-9a-f]{64}$/i)
const date = z.iso.datetime({ offset: true })
const target = z.strictObject({ tenantId: id, organizationId: id, membershipId: id })
const named = z.object({ id, name: z.string() })
const path = named.extend({ path: z.string() })
const exclusion = z.strictObject({ applicationId: id, permissionId: id })
export const personalRestrictionSchema = z.strictObject({ applicationId: id, resource: z.enum(["employee-member", "customer-member", "notification"]), action: z.enum(["read", "detail", "publish"]), disabled: z.boolean(), retain: policyAllowSchema.nullable(), exclude: policyAllowSchema.nullable() })
  .refine(value => value.resource === "notification" ? value.action === "publish" : value.action !== "publish", "资源操作未登记")
export const customizationConfiguration = z.strictObject({ functionExclusions: z.array(exclusion).max(128), dataRestrictions: z.array(personalRestrictionSchema).max(128) })
export type CustomizationConfiguration = z.infer<typeof customizationConfiguration>
export type MemberTarget = z.infer<typeof target>
export type CustomizationTarget = Pick<MemberTarget, "organizationId" | "membershipId"> & { tenantId?: string }
export type PersonalRestriction = z.infer<typeof personalRestrictionSchema>
const count = z.number().int().nonnegative().max(8)
const catalog = z.object({ tenant: named, organization: path, member: z.object({ id, username: z.string(), realName: z.string() }), counts: z.object({ departments: count, positions: count, roles: count }), applications: z.array(named.extend({ code: z.string(), native: z.boolean(), resources: z.array(z.object({resource: z.string(), action: z.string(), conditions: z.array(z.string())})), functions: z.array(z.object({ id, code: z.string(), label: z.string().optional() })), unsupportedReason: z.string().nullable() })), departments: z.array(path), organizationOptions: z.array(path), positions: z.array(named), policies: z.array(named) })
const state = z.object({ target, version, revision: z.number().int().nonnegative(), configuration: customizationConfiguration, canManage: z.boolean(), readOnlyReason: z.string().nullable(), catalog,
  sourceStatus: z.object({ basis: z.string(), functionExclusions: z.array(exclusion.extend({ dormant: z.boolean(), retired: z.boolean() })), dataRestrictions: z.array(z.object({ applicationId: id, resource: z.string(), action: z.string(), dormant: z.boolean() })) }),
  capabilities: z.object({ structuralPreview: z.boolean(), effectiveImpact: z.boolean(), onlineWrite: z.boolean() }), limits: z.object({ functionExclusions: z.number().int().positive(), dataRestrictions: z.number().int().positive() }) })
const atom = z.union([z.strictObject({ Organizations: z.array(id) }), z.strictObject({ Departments: z.array(id) }), z.strictObject({ SelfMember: id })])
const predicate = z.array(z.array(atom))
const source = z.object({ assignment: id, position: id, department: id.nullable(), policy: id, revision: z.number().int(), predicate, rule: z.object({ resource: z.string(), action: z.string(), allow: policyAllowSchema }) })
export const effectiveApplication = z.object({ contractVersion: z.literal("platform-effective-authorization/1"), applicationId: id, target, version, expiresAt: date,
  functions: z.record(id, z.object({ code: z.string(), label: z.string().optional(), roles: z.array(id), within_ceiling: z.boolean(), excluded: z.boolean(), requires: z.array(id), allowed: z.boolean() })),
  hardBoundary: z.array(id), resources: z.record(z.string(), z.record(z.string(), z.object({ sources: z.array(source), disabled: z.boolean(), retain: predicate.nullable(), exclude: predicate.nullable() }))) })
const impact = z.object({ status: z.literal("AVAILABLE"), before: z.array(effectiveApplication), after: z.array(effectiveApplication) })
const request = customizationConfiguration.extend({ expectedVersion: version, operationId: id, reason: z.string(), previewToken: z.string().min(1) })
const preview = z.object({ target, version, before: customizationConfiguration, after: customizationConfiguration, changes: z.record(z.string(), z.unknown()), mayExpand: z.boolean(), effectiveImpact: impact, canSave: z.boolean(), request, previewToken: z.string().min(1), expiresAt: date })
const receipt = state.extend({ operationId: id, auditId: z.number().int().positive().nullable() })
export type CustomizationState = z.infer<typeof state>
export type CustomizationCatalog = z.infer<typeof catalog>
export type CustomizationPreview = z.infer<typeof preview>
export type EffectiveApplication = z.infer<typeof effectiveApplication>
export type Allow = z.infer<typeof policyAllowSchema>

function ensure(ok: unknown): asserts ok { if (!ok) throw new ApiError("成员权限响应不完整或与当前目标不匹配，请重新读取", "PROTOCOL_ERROR", 502) }
function parse<T>(schema: z.ZodType<T>, raw: unknown): T { const r = schema.safeParse(raw); ensure(r.success); return r.data }
function same(actual: MemberTarget, expected: CustomizationTarget) { ensure(actual.organizationId === expected.organizationId && actual.membershipId === expected.membershipId) }
export function configurationKey(config: CustomizationConfiguration) {
  const ordered = (v: unknown): unknown => Array.isArray(v) ? v.map(ordered) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => a.localeCompare(b)).map(([k, x]) => [k, ordered(x)])) : v
  return JSON.stringify(ordered({ functionExclusions: [...config.functionExclusions].sort((a, b) => `${a.applicationId}/${a.permissionId}`.localeCompare(`${b.applicationId}/${b.permissionId}`)), dataRestrictions: [...config.dataRestrictions].sort((a, b) => `${a.applicationId}/${a.resource}/${a.action}`.localeCompare(`${b.applicationId}/${b.resource}/${b.action}`)) }))
}
const base = (t: CustomizationTarget) => `/api/memberships/${id.parse(t.membershipId)}/customizations`
export const memberCustomizationsApi = {
  async read(t: CustomizationTarget, signal?: AbortSignal) { const r = parse(state, await api.get(base(t), { signal })); same(r.target, t); ensure(r.catalog.tenant.id === r.target.tenantId && r.catalog.organization.id === r.target.organizationId); return r },
  async effective(t: CustomizationTarget, signal?: AbortSignal) {
    const r = parse(z.object({ target, contractVersion: z.literal("platform-effective-authorization/1"), applications: z.array(effectiveApplication) }), await api.get(`/api/memberships/${id.parse(t.membershipId)}/effective-authorization`, { signal })); same(r.target, t)
    ensure(new Set(r.applications.map(a => a.applicationId)).size === r.applications.length)
    for (const a of r.applications) { same(a.target, t); ensure(Date.parse(a.expiresAt) > Date.now()) }
    return r
  },
  async preview(t: CustomizationTarget, config: CustomizationConfiguration, expectedVersion: string, operationId: string, reason: string) {
    const body = { ...customizationConfiguration.parse(config), expectedVersion: version.parse(expectedVersion), operationId: id.parse(operationId), reason: reason.trim() }
    const raw = await api.post<unknown>(`${base(t)}/preview`, body); const r = parse(preview, raw); same(r.target, t)
    ensure(r.version === expectedVersion && r.request.expectedVersion === expectedVersion && r.request.operationId === operationId && r.request.reason === body.reason && r.request.previewToken === r.previewToken && r.canSave && Date.parse(r.expiresAt) > Date.now())
    ensure(configurationKey(r.after) === configurationKey(config) && configurationKey(r.request) === configurationKey(config))
    for (const side of [r.effectiveImpact.before, r.effectiveImpact.after]) { ensure(new Set(side.map(a => a.applicationId)).size === side.length); for (const app of side) { same(app.target, t); ensure(Date.parse(app.expiresAt) > Date.now()) } }
    return r
  },
  async save(t: CustomizationTarget, review: CustomizationPreview) { const r = parse(receipt, await api.put(base(t), review.request)); same(r.target, t); ensure(r.operationId === review.request.operationId); return r },
  async result(t: CustomizationTarget, operation: string) { const r = parse(receipt, await api.get(`/api/permission-operations/${id.parse(operation)}`)); same(r.target, t); ensure(r.operationId === operation); return r },
}
