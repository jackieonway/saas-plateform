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
  remarks: string
  operationCode: string
  variantKey: string
  functionRequirement: string
  status: "ENABLED" | "DISABLED"
  endpoint: InterfaceEndpoint
  menuReferences: InterfaceReference[]
}
export type InterfaceCatalogResponse = { applicationId: string; operations: InterfaceOperation[] }
export type InterfaceTreeResponse = { applicationId: string; nodes: InterfaceNode[] }

export type InterfaceRegistration = {
  applicationId: string; menuId: string; name: string; remarks?: string; method: string; routeTemplate: string;
  operationCode: string; variantKey: string; functionRequirement?: string
}
export const interfaceCatalogApi = {
  catalog: (applicationId: string, signal?: AbortSignal) =>
    api.get<InterfaceCatalogResponse>(`/api/interface-catalog${qs({ applicationId })}`, { signal }),
  tree: (applicationId: string, signal?: AbortSignal) =>
    api.get<InterfaceTreeResponse>(`/api/interface-catalog/tree${qs({ applicationId })}`, { signal }),
  register: (body: {
    applicationId: string
    menuId: string
    name: string
    remarks?: string
    method: string
    routeTemplate: string
    operationCode: string
    variantKey: string
    functionRequirement?: string
  }) => api.post<{ operationId: string }>("/api/interface-catalog/registrations", body),
  update: (id: string, body: { registration: InterfaceRegistration; status: "ENABLED" | "DISABLED"; references: Array<{menuId: string; primary: boolean; sortOrder: number}> }) =>
    api.put(`/api/interface-catalog/operations/${id}`, body),
  remove: (id: string) => api.del(`/api/interface-catalog/operations/${id}`),
}
