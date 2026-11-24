import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Webhook } from "lucide-react"
import { interfaceCatalogApi, type InterfaceNode, type InterfaceOperation } from "@/api/interface-catalog"
import { applicationsApi } from "@/api/applications"
import { asArray } from "@/lib/api"
import type { ApplicationRecord } from "@/api/types"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { PageHeader } from "@/components/layout/PageHeader"
import { Button } from "@/components/ui/button"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { ErrorState } from "@/components/states"
import { EntityTreePicker, filterTree, type PickerNode } from "@/components/EntityTreePicker"
import { selectClass } from "@/pages/system/data-policies/PolicyRules"

const methods = ["GET", "POST", "PUT", "PATCH", "DELETE"] as const
type Draft = {
  menuId: string
  name: string
  method: (typeof methods)[number]
  routeTemplate: string
  operationCode: string
  variantKey: string
  functionRequirement: string
  status: "ENABLED" | "DISABLED"
  supportsDataPermission: boolean
  resource: string
  action: string
}

const emptyDraft = (menuId = ""): Draft => ({
  menuId,
  name: "",
  method: "GET",
  routeTemplate: "",
  operationCode: "",
  variantKey: "default",
  functionRequirement: "",
  status: "ENABLED",
  supportsDataPermission: false,
  resource: "",
  action: "",
})

function interfacePickerTree(nodes: InterfaceNode[]): PickerNode[] {
  const mapped = new Map(nodes.map((node) => [node.id, {
    id: node.id,
    name: `${node.name}${node.type === "BUTTON" ? "（按钮）" : ""}`,
    code: node.permission || node.path || undefined,
    selectable: node.type === "MENU" || node.type === "BUTTON",
    children: [],
  } as PickerNode]))
  const roots: PickerNode[] = []
  for (const node of nodes) {
    const current = mapped.get(node.id)!
    const parent = node.parentId ? mapped.get(node.parentId) : undefined
    if (parent) parent.children!.push(current)
    else roots.push(current)
  }
  return roots
}

function integrationVariant(status?: string) {
  return status === "READY" ? "default" : status === "INVALID" ? "destructive" : "secondary"
}

export default function InterfaceCatalogPage() {
  const client = useQueryClient()
  const permissions = usePermissionsQuery()
  const applications = useQuery({
    queryKey: ["interface-catalog", "applications"],
    queryFn: async ({ signal }) => {
      const rows = await applicationsApi.list()
      return asArray<ApplicationRecord>(rows).filter((item) => item.status === "ENABLED")
    },
    retry: false,
  })
  const [applicationId, setApplicationId] = useState("")
  const selectedApp = applications.data?.find((item) => item.id === applicationId) ?? applications.data?.[0]
  const activeApp = selectedApp?.id ?? ""
  const catalog = useQuery({
    queryKey: ["interface-catalog", activeApp, "operations"],
    queryFn: ({ signal }) => interfaceCatalogApi.catalog(activeApp, signal),
    enabled: !!activeApp,
    retry: false,
  })
  const tree = useQuery({
    queryKey: ["interface-catalog", activeApp, "tree"],
    queryFn: ({ signal }) => interfaceCatalogApi.tree(activeApp, signal),
    enabled: !!activeApp,
    retry: false,
  })
  const [draft, setDraft] = useState<Draft>(emptyDraft())
  const [message, setMessage] = useState("")
  const canWrite = permissions.data?.permissions.includes("system:interface:write") ?? false
  const canVerify = permissions.data?.permissions.includes("system:interface:verify") ?? false
  const treeNodes = useMemo(() => interfacePickerTree(tree.data?.nodes ?? []), [tree.data])
  const selection = useMemo(() => {
    const find = (nodes: InterfaceNode[], id: string): InterfaceNode | undefined => {
      for (const node of nodes) {
        if (node.id === id) return node
        const nested = (node as InterfaceNode & { children?: InterfaceNode[] }).children
        if (nested) {
          const found = find(nested, id)
          if (found) return found
        }
      }
      return undefined
    }
    return find(tree.data?.nodes ?? [], draft.menuId)
  }, [tree.data, draft.menuId])
  const refresh = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: ["interface-catalog", activeApp, "operations"] }),
      client.invalidateQueries({ queryKey: ["interface-catalog", activeApp, "tree"] }),
    ])
  }
  const register = useMutation({
    mutationFn: () => interfaceCatalogApi.register({
      applicationId: activeApp,
      menuId: draft.menuId,
      name: draft.name,
      method: draft.method,
      routeTemplate: draft.routeTemplate,
      operationCode: draft.operationCode,
      variantKey: draft.variantKey,
      functionRequirement: draft.functionRequirement || undefined,
      supportsDataPermission: draft.supportsDataPermission,
      resource: draft.supportsDataPermission ? draft.resource : undefined,
      action: draft.supportsDataPermission ? draft.action : undefined,
    }),
    onSuccess: async () => {
      setDraft(emptyDraft(draft.menuId))
      setMessage("接口已登记")
      await refresh()
    },
    onError: (error) => setMessage(error.message),
  })
  const updateOperation = useMutation({
    mutationFn: ({ operation, values }: { operation: InterfaceOperation; values: Partial<Draft> }) => interfaceCatalogApi.settings(operation.id, {
      name: values.name ?? operation.name,
      functionRequirement: values.functionRequirement ?? operation.functionRequirement,
      status: values.status ?? operation.status,
      supportsDataPermission: values.supportsDataPermission ?? operation.supportsDataPermission,
    }),
    onSuccess: async () => {
      setMessage("接口设置已保存")
      await refresh()
    },
    onError: (error) => setMessage(error.message),
  })

  if (applications.isError) return <ErrorState message={applications.error.message} onRetry={() => applications.refetch()} />
  if (!applications.data?.length) return <div className="rounded-lg border p-5">没有可维护的应用。</div>

  return <div className="space-y-5">
    <PageHeader title="接口管理" description="按应用菜单权限树登记接口操作、维护引用和数据权限支持标识。" icon={<Webhook className="size-5" />} />
    <div className="flex flex-wrap items-center gap-3 rounded-lg border px-4 py-3 text-sm">
      <span>应用</span>
      <select className={selectClass} value={activeApp} onChange={(event) => { setApplicationId(event.target.value); setDraft(emptyDraft()); setMessage("") }}>
        {applications.data.map((item) => <option key={item.id} value={item.id}>{item.name}（{item.code}）</option>)}
      </select>
      <Badge variant="outline">共 {catalog.data?.operations.length ?? 0} 个接口操作</Badge>
      {canVerify && <Badge variant="secondary">可执行接入核验</Badge>}
    </div>
    {message && <p role="status" className="rounded-md border px-3 py-2 text-sm">{message}</p>}
    <div className="grid gap-5 xl:grid-cols-[320px_1fr]">
      <section className="space-y-3 rounded-lg border p-4" aria-label="接口登记">
        <h2 className="text-sm font-semibold">登记接口</h2>
        <EntityTreePicker
          nodes={treeNodes}
          value={draft.menuId || null}
          placeholder="选择页面或按钮"
          ariaLabel="接口归属菜单"
          selectedLabel={selection ? `${selection.name}${selection.type === "BUTTON" ? "（按钮）" : ""}` : undefined}
          onSelect={(id) => setDraft({ ...draft, menuId: id ?? "" })}
          disabled={!canWrite}
        />
        <Input aria-label="接口名称" placeholder="接口名称" value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} disabled={!canWrite} />
        <div className="grid grid-cols-2 gap-2">
          <select className={selectClass} aria-label="HTTP 方法" value={draft.method} onChange={(event) => setDraft({ ...draft, method: event.target.value as Draft["method"] })} disabled={!canWrite}>
            {methods.map((method) => <option key={method}>{method}</option>)}
          </select>
          <Input aria-label="路由模板" placeholder="/api/orders/{id}" value={draft.routeTemplate} onChange={(event) => setDraft({ ...draft, routeTemplate: event.target.value })} disabled={!canWrite} />
        </div>
        <Input aria-label="操作编号" placeholder="operation-code" value={draft.operationCode} onChange={(event) => setDraft({ ...draft, operationCode: event.target.value })} disabled={!canWrite} />
        <Input aria-label="语义变体" placeholder="variant-key" value={draft.variantKey} onChange={(event) => setDraft({ ...draft, variantKey: event.target.value })} disabled={!canWrite} />
        <Input aria-label="功能要求" placeholder="功能要求（可选）" value={draft.functionRequirement} onChange={(event) => setDraft({ ...draft, functionRequirement: event.target.value })} disabled={!canWrite} />
        <label className="flex items-center gap-2 text-sm"><Switch checked={draft.supportsDataPermission} onCheckedChange={(checked) => setDraft({ ...draft, supportsDataPermission: checked })} disabled={!canWrite} />支持数据权限</label>
        {draft.supportsDataPermission && <div className="grid grid-cols-2 gap-2">
          <Input aria-label="数据权限资源" placeholder="resource" value={draft.resource} onChange={(event) => setDraft({ ...draft, resource: event.target.value })} disabled={!canWrite} />
          <Input aria-label="数据权限动作" placeholder="read" value={draft.action} onChange={(event) => setDraft({ ...draft, action: event.target.value })} disabled={!canWrite} />
        </div>}
        <Button disabled={!canWrite || !draft.menuId || !draft.name || !draft.routeTemplate || !draft.operationCode || register.isPending} onClick={() => register.mutate()}>
          登记接口
        </Button>
      </section>
      <section className="space-y-3">
        {tree.isError && <ErrorState message={tree.error.message} onRetry={() => tree.refetch()} />}
        {catalog.isError && <ErrorState message={catalog.error.message} onRetry={() => catalog.refetch()} />}
        {catalog.isPending && <p role="status">正在读取接口目录…</p>}
        {catalog.data?.operations.map((operation) => <article key={operation.id} className="rounded-lg border p-4">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="font-semibold">{operation.name}</h2>
            <Badge variant="outline">{operation.endpoint.method}</Badge>
            <code className="text-xs">{operation.endpoint.routeTemplate}</code>
            <Badge variant={operation.supportsDataPermission ? "default" : "secondary"}>{operation.supportsDataPermission ? "支持数据权限" : "不支持数据权限"}</Badge>
            <Badge variant={integrationVariant(operation.capability?.integrationStatus)}>接入：{operation.capability?.integrationStatus ?? "未配置"}</Badge>
          </div>
          <p className="mt-2 text-xs text-muted-foreground">操作编号 {operation.operationCode} · 变体 {operation.variantKey} · 来源 {operation.endpoint.source}</p>
          <p className="mt-1 text-sm">引用位置：{operation.menuReferences.map((item) => `${item.name}${item.primary ? "（主）" : ""}`).join("、") || "未归属"}</p>
          {operation.capability && <p className="mt-1 text-xs">数据权限键：{operation.capability.resource}/{operation.capability.action} · 版本 {operation.capability.version}</p>}
          {canWrite && <div className="mt-3 flex flex-wrap items-center gap-3 text-sm">
            <label className="flex items-center gap-2"><Switch checked={operation.supportsDataPermission} onCheckedChange={(checked) => updateOperation.mutate({ operation, values: { supportsDataPermission: checked } })} disabled={updateOperation.isPending} />支持数据权限</label>
            <select className={selectClass} aria-label={`${operation.name}状态`} value={operation.status} onChange={(event) => updateOperation.mutate({ operation, values: { status: event.target.value as Draft["status"] } })} disabled={updateOperation.isPending}>
              <option value="ENABLED">启用</option>
              <option value="DISABLED">停用</option>
            </select>
          </div>}
        </article>)}
        {catalog.data && !catalog.data.operations.length && <p className="rounded-lg border p-5">当前应用还没有登记接口操作。</p>}
      </section>
    </div>
  </div>
}
