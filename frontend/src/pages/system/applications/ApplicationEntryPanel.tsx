import * as React from "react"
import { useQuery } from "@tanstack/react-query"
import { ArrowRight, Loader2, Rocket } from "lucide-react"
import { applicationsApi } from "@/api/applications"
import type { ApplicationEnvironment, ApplicationRecord } from "@/api/types"
import { Button } from "@/components/ui/button"
import { Badge } from "@/components/ui/badge"
import { ErrorState } from "@/components/states"
import { ApplicationUrlEntryForm } from "./ApplicationUrlEntryForm"
import { isQiankunApp } from "./application-setup-policy"

type Props = {
  application: ApplicationRecord
  environment: ApplicationEnvironment
  onChanged?: () => void
  onContinue?: () => void
  onBusyChange?: (busy: boolean) => void
}

/** 只维护每个环境的已部署地址；版本管理与交付运维已下线，不再提供版本登记与分发入口。 */
export function ApplicationEntryPanel({ application, environment, onChanged, onContinue, onBusyChange }: Props) {
  const [entryBusy, setEntryBusy] = React.useState(false)
  const urlEntryQuery = useQuery({
    queryKey: ["application-url-entry", application.id, environment],
    queryFn: () => applicationsApi.urlEntry(application.id, environment),
    retry: 1,
    staleTime: 0,
  })
  const urlEntryReady = urlEntryQuery.isSuccess && !urlEntryQuery.isPlaceholderData
    && (urlEntryQuery.data === null || urlEntryQuery.data?.applicationId === application.id && urlEntryQuery.data.environment === environment)
  const urlEntry = urlEntryReady ? urlEntryQuery.data ?? null : null
  const compatible = isQiankunApp(application)
  const enabled = application.status === "ENABLED"
  const busy = entryBusy

  return (
    <section aria-label={`${application.name}应用入口`} className="min-w-0">
      <header className="shrink-0 border-b pb-4">
        <h3 className="flex items-center gap-2 text-base font-semibold"><Rocket className="size-5 text-primary" />配置应用入口</h3>
        <p className="mt-1 text-sm text-muted-foreground">填写已部署应用的地址即可接入。</p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Badge variant="outline" className="font-mono">{application.code}</Badge>
          <Badge variant={compatible ? "secondary" : "destructive"}>{compatible ? "qiankun · HTML" : "需重新配置 qiankun 入口"}</Badge>
          {!enabled && <Badge variant="destructive">应用已停用</Badge>}
        </div>
      </header>
      <div className="pt-5">
        {urlEntryQuery.isError && <div className="mb-4"><ErrorState message={urlEntryQuery.error.message} onRetry={() => urlEntryQuery.refetch()} /></div>}
        <ApplicationUrlEntryForm
          key={`${application.id}:${environment}`}
          application={application}
          environment={environment}
          entry={urlEntry}
          ready={urlEntryReady}
          busy={busy}
          onBusyChange={setEntryBusy}
          onChanged={() => onChanged?.()}
        />
        {onContinue && (
          <div className="mt-5 flex flex-wrap items-center justify-between gap-3 border-t pt-4">
            <p className="max-w-sm text-xs leading-relaxed text-muted-foreground">
              {compatible && urlEntry ? "入口已配置，可查看接入检查结果。" : "保存应用入口后，可查看接入检查结果。"}
            </p>
            <Button type="button" disabled={busy} onClick={onContinue}>查看接入检查<ArrowRight className="size-4" /></Button>
          </div>
        )}
        {busy && <div className="mt-4 flex items-center gap-2 border-t pt-3 text-xs text-muted-foreground" role="status"><Loader2 className="size-3.5 animate-spin" />正在保存应用入口，完成后可继续。</div>}
      </div>
    </section>
  )
}
