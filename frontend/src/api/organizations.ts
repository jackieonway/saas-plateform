import { api } from "@/lib/api"
import type { AuthorizationResp, AuthorizationPayload, OrgPayload, EntityCreationResult } from "./types"

export interface OrganizationDeletionPreview {
  id: string
  name: string
  canDelete: boolean
  blockedReason: string | null
  organizationCount: number
  memberCount: number
  roleCount: number
  departmentCount: number
}

export const organizationsApi = {
  tree: (tenantId: string) => api.get<unknown>(`/api/organizations/tree?tenantId=${encodeURIComponent(tenantId)}`),
  create: (body: OrgPayload) => api.post<EntityCreationResult>("/api/organizations", body),
  update: (id: string, body: OrgPayload) => api.put(`/api/organizations/${id}`, body),
  initializeAdministrator: (id: string) => api.post<EntityCreationResult>(`/api/organizations/${id}/initialize-administrator`, {}),
  remove: (id: string) => api.del(`/api/organizations/${id}`),
  deletionPreview: (id: string) => api.get<OrganizationDeletionPreview>(`/api/organizations/${id}/deletion-preview`),
  setStatus: (id: string, status: string) => api.put(`/api/organizations/${id}/status`, { status }),

  authorizations: (id: string) => api.get<AuthorizationResp>(`/api/organizations/${id}/authorizations`),
  saveAuthorizations: (id: string, body: AuthorizationPayload) =>
    api.put(`/api/organizations/${id}/authorizations`, body),
}
