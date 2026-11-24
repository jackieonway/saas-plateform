import { api, qs } from "@/lib/api"

export type InterfaceNode = {
  id: string
  parentId: string | null
  name: string
  path: string | null
  type: "DIR" | "MENU" | "BUTTON"
  permission: string
  sortOrder: number
}
export type InterfaceCapability = {
  resource: string
  action: string
  requestedConditions: unknown[]
  verifiedConditions: unknown[]
  binding: string | null
  integrationStatus: "PENDING" | "READY" | "INVALID"
  verifiedContractDigest: string | null
  verificationEvidence: string
  version: number
}
export type InterfaceEndpoint = {
  id: string
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE"
  routeTemplate: string
  source: "MANUAL" | "APPLICATION_IMPORT" | "NATIVE"
}
export type InterfaceReference = {
  menuId: string
  name: string
  path: string | null
  type: "MENU" | "BUTTON"
  primary: boolean
  sortOrder: number
}
export type InterfaceOperation = {
  id: string
  applicationId: string
  name: string
  operationCode: string
  variantKey: string
  functionRequirement: string
  status: "ENABLED" | "DISABLED"
  supportsDataPermission: boolean
  endpoint: InterfaceEndpoint
  capability: InterfaceCapability | null
  menuReferences: InterfaceReference[]
}
export type InterfaceCatalogResponse = { applicationId: string; operations: InterfaceOperation[] }
export type InterfaceTreeResponse = { applicationId: string; nodes: InterfaceNode[] }

export const interfaceCatalogApi = {
  catalog: (applicationId: string, signal?: AbortSignal) =>
    api.get<InterfaceCatalogResponse>(`/api/interface-catalog${qs({ applicationId })}`, { signal }),
  tree: (applicationId: string, signal?: AbortSignal) =>
    api.get<InterfaceTreeResponse>(`/api/interface-catalog/tree${qs({ applicationId })}`, { signal }),
  register: (body: {
    applicationId: string
    menuId: string
    name: string
    method: string
    routeTemplate: string
    operationCode: string
    variantKey: string
    functionRequirement?: string
    supportsDataPermission: boolean
    resource?: string
    action?: string
  }) => api.post<{ operationId: string }>("/api/interface-catalog/registrations", body),
  settings: (id: string, body: {
    name: string
    functionRequirement: string
    status: "ENABLED" | "DISABLED"
    supportsDataPermission: boolean
  }) => api.put(`/api/interface-catalog/operations/${id}/settings`, body),
  references: (id: string, body: { references: Array<{ menuId: string; primary: boolean; sortOrder: number }> }) =>
    api.put(`/api/interface-catalog/operations/${id}/menu-references`, body),
  integration: (id: string, signal?: AbortSignal) =>
    api.get<{ operationId: string; supportsDataPermission: boolean; capability: InterfaceCapability | null }>(
      `/api/interface-catalog/operations/${id}/integration`,
      { signal },
    ),
}
