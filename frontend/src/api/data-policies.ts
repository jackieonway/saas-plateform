import { z } from "zod";
import { api, ApiError } from "@/lib/api";
import { isUuidV7 } from "@/lib/uuid";

const id = z.string().refine(isUuidV7);
const version = z.string().regex(/^[0-9a-f]{64}$/);
const status = z.enum(["ENABLED", "DISABLED"]);
const item = z.object({ id, includeDescendants: z.boolean() });
const target = z.literal("MEMBER_DEPARTMENTS");
const condition = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("ORGANIZATION_RELATION"),
    relation: z.enum([
      "CURRENT_ORG",
      "CURRENT_ORG_SUBTREE",
      "TENANT_WITHIN_CEILING",
    ]),
  }),
  z.object({
    type: z.literal("DEPARTMENT_RELATION"),
    relation: z.enum([
      "MEMBER_DEPARTMENTS",
      "MEMBER_DEPARTMENT_SUBTREES",
      "ASSIGNMENT_DEPARTMENT",
      "ASSIGNMENT_DEPARTMENT_SUBTREE",
    ]),
    target,
  }),
  z.object({ type: z.literal("ORGANIZATION_SET"), items: z.array(item) }),
  z.object({ type: z.literal("DEPARTMENT_SET"), items: z.array(item), target }),
  z.object({
    type: z.literal("SUBJECT_RELATION"),
    relation: z.literal("MEMBER_SELF"),
  }),
]);
const text = { name: z.string(), code: z.string() };
const rule = z.object({
  resource: z.string(),
  action: z.string(),
  allow: z.object({ anyOf: z.array(z.object({ allOf: z.array(condition) })) }),
});
export const policyAllowSchema = rule.shape.allow;
const policy = z.object({
  id,
  ...text,
  organization_id: id,
  application_id: id,
  status,
  draft: z.array(rule),
  draft_version: z.number().int(),
  published_version: z.number().int().nullable(),
  published_name: z.string().nullable(),
});
const named = z.object({ id, name: z.string() });
const path = named.extend({ path: z.string() });
const impact = z.object({
  positionIds: z.array(id),
  positions: z.array(named),
  memberCount: z.number().int().nonnegative(),
  memberCountTruncated: z.boolean(),
});
const resource = z.object({
  resource: z.string(),
  action: z.string(),
  conditions: z.array(z.string()),
  menuName: z.string().optional(),
  menuId: id.optional(),
});
const query = resource.extend({
  name: z.string(),
  method: z.enum(["GET", "POST"]),
  path: z.string(),
  memberType: z.enum(["EMPLOYEE", "CUSTOMER"]).nullable().optional(),
  binding: z.string().optional(),
  status: status.optional(),
  implemented: z.boolean().optional().default(true),
  configurable: z.boolean().optional().default(true),
  configurationDrift: z.boolean().optional().default(false),
  orphaned: z.boolean().optional().default(false),
  defaultMenuPath: z.string().nullable().optional(),
});
const menu = named.extend({
  parentId: id.nullable(),
  path: z.string().nullable(),
  type: z.enum(["DIR", "MENU"]),
  icon: z.string().optional(),
  queries: z.array(query),
});
const catalog = z.object({
  organizationId: id,
  applications: z.array(
    named.extend({
      code: z.string().optional(),
      resources: z.array(resource),
      menus: z.array(menu).default([]),
      publishable: z.boolean(),
    }),
  ),
  departments: z.array(path),
  organizationOptions: z.array(path),
  canPublish: z.boolean(),
});
const snapshot = z.object({
  policies: z.array(policy),
  links: z.array(
    z.object({ position_id: id, policy_id: id, organization_id: id }),
  ),
});
const details = z.object({
  targetId: id,
  organizationId: id,
  version,
  snapshot,
  publishedRevisions: z.array(
    z.object({ ...text, version: z.number().int(), rules: z.array(rule) }),
  ),
  references: impact,
  canManage: z.boolean(),
});
const listing = z.object({
  target: z.object({ organizationId: id }),
  version,
  records: z.array(policy),
  total: z.number().int().nonnegative(),
  offset: z.number().int(),
  canManage: z.boolean(),
});
const kinds = ["create", "draft", "publish", "status", "links"] as const;
export type PolicyKind = (typeof kinds)[number];
export const isPolicyKind = (s: unknown): s is PolicyKind =>
  kinds.some((kind) => kind === s);
export type PolicyCondition = z.infer<typeof condition>;
export type PolicyRule = z.infer<typeof rule>;
export type PolicyRecord = z.infer<typeof policy>;
export type PolicyCatalog = z.infer<typeof catalog>;

export type PlatformQueryEndpoint = {
  applicationId: string;
  applicationCode: string;
  applicationName: string;
  menuId?: string | null;
  name: string;
  method: "GET" | "POST";
  path: string;
  resource: string;
  action: string;
  status: "ENABLED" | "DISABLED";
  builtin: boolean;
  declared: boolean;
  registered: boolean;
  capability: boolean;
};
export type PlatformQueryCatalog = {
  organizationId: string;
  applications: Array<{
    id: string;
    code: string;
    name: string;
    menus: Array<{ id: string; parentId: string | null; name: string; path: string | null; type: "DIR" | "MENU" }>;
    capabilities: Array<{ resource: string; action: string; scopes: string[] }>;
    endpoints: PlatformQueryEndpoint[];
  }>;
};

export type PolicyImpact = z.infer<typeof impact>;
export type PolicyDetail = z.infer<typeof details>;
export type PolicyFields = { name: string; code: string; rules: PolicyRule[] };
export type PolicyIntent = {
  kind: PolicyKind;
  target: string;
  version: string;
  body: Record<string, unknown>;
};
const preview = z.object({
  targetId: id,
  kind: z.enum(kinds),
  version,
  request: z.record(z.string(), z.unknown()),
  previewToken: z.string().min(1),
  expiresAt: z.iso.datetime({ offset: true }),
  impact,
});
const receipt = z.object({
  policyId: id,
  operationId: id,
  auditId: z.number().int().positive(),
  version,
  snapshot,
});
export type PolicyPreview = z.infer<typeof preview>;
export type PolicyReceipt = z.infer<typeof receipt>;

function requireMatch(ok: unknown): asserts ok {
  if (!ok)
    throw new ApiError(
      "数据权限响应无效或与当前操作不匹配，请重新读取",
      "PROTOCOL_ERROR",
      502,
    );
}
function decode<T>(schema: z.ZodType<T>, raw: unknown): T {
  const result = schema.safeParse(raw);
  requireMatch(result.success);
  return result.data;
}
const base = "/api/data-policies";
export const dataPoliciesApi = {
  async organizations(signal?: AbortSignal) {
    return decode(
      z.object({ organizations: z.array(path.extend({ tenantId: id, tenantName: z.string(), parentId: id.nullable(), organizationAncestors: z.array(named.extend({ parentId: id.nullable() })).default([]) })) }),
      await api.get(`${base}/catalog`, { signal }),
    ).organizations;
  },
  async catalog(org: string, signal?: AbortSignal) {
    const result = decode(
      catalog,
      await api.get(`${base}/catalog?organizationId=${id.parse(org)}`, {
        signal,
      }),
    );
    requireMatch(result.organizationId === org);
    return result;
  },
  async saveQueryEndpoint(input: {
    applicationId: string;
    menuId: string;
    name: string;
    resource: string;
    action: string;
    status: "ENABLED" | "DISABLED";
  }) {
    const result = decode(
      z.object({ saved: z.literal(true) }),
      await api.put(`${base}/query-endpoints`, input),
    );
    return result;
  },
  async platformQueryCatalog(signal?: AbortSignal) {
    return await api.get(`${base}/query-endpoints/catalog`, { signal }) as PlatformQueryCatalog;
  },
  async createQueryEndpoint(input: {
    applicationId: string;
    menuId: string;
    name: string;
    method: "GET" | "POST";
    path: string;
    resource?: string;
    action?: string;
    status: "ENABLED" | "DISABLED";
  }) {
    return decode(z.object({ saved: z.literal(true) }), await api.post(`${base}/query-endpoints`, input));
  },
  async updatePlatformQueryEndpoint(input: {
    applicationId: string;
    menuId: string;
    name: string;
    resource: string;
    action: string;
    status: "ENABLED" | "DISABLED";
  }) {
    return decode(z.object({ saved: z.literal(true) }), await api.put(`${base}/query-endpoints/platform`, input));
  },
  async deleteQueryEndpoint(input: { applicationId: string; resource: string; action: string }) {
    return decode(z.object({ deleted: z.literal(true) }), await api.del(`${base}/query-endpoints`, input));
  },
  async list(org: string, offset: number, signal?: AbortSignal) {
    const result = decode(
      listing,
      await api.get(
        `${base}?organizationId=${id.parse(org)}&offset=${offset}`,
        { signal },
      ),
    );
    requireMatch(
      result.target.organizationId === org &&
        result.offset === offset &&
        result.records.every((row) => row.organization_id === org),
    );
    return result;
  },
  async details(
    target: string,
    org: string,
    position: boolean,
    signal?: AbortSignal,
  ) {
    const path = position
      ? `/api/positions/${id.parse(target)}/data-policies`
      : `${base}/${id.parse(target)}`;
    const result = decode(details, await api.get(path, { signal }));
    requireMatch(
      result.targetId === target &&
        result.organizationId === org &&
        result.snapshot.policies.every((row) => row.organization_id === org) &&
        result.snapshot.links.every((link) => link.organization_id === org),
    );
    return result;
  },
  async preview(intent: PolicyIntent, reason: string, operationId: string) {
    const request: Record<string, unknown> = {
      ...intent.body,
      expectedVersion: intent.version,
      operationId,
      reason,
    };
    const raw = await api.post("/api/permission-previews", {
      kind: `policy-${intent.kind}`,
      target: intent.target,
      request,
    });
    const result = decode(preview, raw);
    requireMatch(
      result.targetId === intent.target &&
        result.kind === intent.kind &&
        result.version === intent.version &&
        result.request.expectedVersion === intent.version &&
        result.request.operationId === operationId &&
        result.request.previewToken === result.previewToken &&
        result.request.draftVersion === request.draftVersion,
    );
    return { ...result, request: (raw as PolicyPreview).request };
  },
  async save(review: PolicyPreview) {
    const { kind, targetId, request } = review;
    const target = id.parse(targetId);
    const raw =
      kind === "create"
        ? await api.post(base, request)
        : kind === "publish"
          ? await api.post(`${base}/${target}/publish`, request)
          : await api.put(
              kind === "links"
                ? `/api/positions/${target}/data-policies`
                : `${base}/${target}/${kind}`,
              request,
            );
    const result = decode(receipt, raw);
    requireMatch(
      result.operationId === request.operationId &&
        (kind === "create"
          ? result.snapshot.policies.some(
              (p) => p.id === result.policyId && p.organization_id === target,
            )
          : result.policyId === target),
    );
    return result;
  },
  async result(operationId: string, kind: PolicyKind, target: string) {
    const result = decode(
      receipt,
      await api.get(`/api/permission-operations/${id.parse(operationId)}`),
    );
    requireMatch(
      result.operationId === operationId &&
        (kind === "create"
          ? result.snapshot.policies.some(
              (p) => p.id === result.policyId && p.organization_id === target,
            )
          : result.policyId === target),
    );
    return result;
  },
};
