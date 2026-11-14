import { api } from "@/lib/api"
import type { DepartmentOrgNode } from "./types"

export interface PositionRecord {
  id: string
  organizationId: string
  name: string
  code: string
  description: string
  sortOrder: number
  status: "ENABLED" | "DISABLED"
  memberCount: number
}
export type PositionPayload = Omit<PositionRecord, "id" | "memberCount">
const payload = (body: PositionPayload): PositionPayload => ({ organizationId: body.organizationId, name: body.name, code: body.code, description: body.description, sortOrder: body.sortOrder, status: body.status })

export const positionsApi = {
  organizations: (signal?: AbortSignal) => api.get<DepartmentOrgNode[]>("/api/positions/organizations", { signal }),
  list: (organizationId: string, signal?: AbortSignal, purpose?: "member-assignment") =>
    api.get<PositionRecord[]>(`/api/positions?organizationId=${encodeURIComponent(organizationId)}${purpose ? `&purpose=${purpose}` : ""}`, { signal }),
  create: (body: PositionPayload) => api.post<PositionRecord>("/api/positions", payload(body)),
  update: (id: string, body: PositionPayload) => api.put<PositionRecord>(`/api/positions/${encodeURIComponent(id)}`, payload(body)),
  remove: (id: string) => api.del(`/api/positions/${encodeURIComponent(id)}`),
}
