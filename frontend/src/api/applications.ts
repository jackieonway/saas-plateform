import { api, qs } from "@/lib/api"
import type {
  ApplicationEnvironment,
  ApplicationPayload,
  ApplicationRecord,
  ApplicationUrlEntryPayload,
  ApplicationUrlEntryRecord,
} from "./types"

export const applicationsApi = {
  list: () => api.get<unknown>("/api/applications"),
  create: (body: ApplicationPayload) => api.post<ApplicationRecord>("/api/applications", body),
  update: (id: string, body: ApplicationPayload) => api.put(`/api/applications/${id}`, body),
  remove: (id: string) => api.del(`/api/applications/${id}`),
  urlEntry: (id: string, environment: ApplicationEnvironment) =>
    api.get<ApplicationUrlEntryRecord | null>(`/api/applications/${encodeURIComponent(id)}/url-entry${qs({ environment })}`),
  setUrlEntry: (id: string, environment: ApplicationEnvironment, body: ApplicationUrlEntryPayload) =>
    api.put<ApplicationUrlEntryRecord>(`/api/applications/${encodeURIComponent(id)}/url-entry${qs({ environment })}`, {
      entryUrl: body.entryUrl, proxyEnabled: body.proxyEnabled,
    }),
  removeUrlEntry: (id: string, environment: ApplicationEnvironment) =>
    api.del(`/api/applications/${encodeURIComponent(id)}/url-entry${qs({ environment })}`),
}
