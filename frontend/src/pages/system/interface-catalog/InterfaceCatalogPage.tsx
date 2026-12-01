import { useMemo, useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { ChevronRight, FolderTree, Pencil, Plus, Search, Trash2, Webhook, X } from "lucide-react"
import { interfaceCatalogApi, type InterfaceNode, type InterfaceOperation, type InterfaceRegistration } from "@/api/interface-catalog"
import { applicationsApi } from "@/api/applications"
import { asArray } from "@/lib/api"
import type { ApplicationRecord } from "@/api/types"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { PageHeader } from "@/components/layout/PageHeader"
import { Button } from "@/components/ui/button"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { ErrorState } from "@/components/states"
import { EntityTreePicker, type PickerNode } from "@/components/EntityTreePicker"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { ALL_INTERFACES, UNASSIGNED_INTERFACES, interfacesForMenu } from "./interface-model"

const methods = ["GET", "POST", "PUT", "PATCH", "DELETE"] as const
const selectClass = "h-9 w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-xs outline-none focus-visible:border-ring focus-visible:ring-ring/50 focus-visible:ring-[3px] disabled:cursor-not-allowed disabled:opacity-50"
type Draft = Omit<InterfaceRegistration, "applicationId"> & { status: "ENABLED" | "DISABLED"; sharedMenuIds: string[] }
const emptyDraft = (menuId = ""): Draft => ({ menuId, name: "", remarks: "", method: "GET", routeTemplate: "", operationCode: "", variantKey: "default", functionRequirement: "", status: "ENABLED", sharedMenuIds: [] })
function pickerTree(nodes: InterfaceNode[]): PickerNode[] {
  const mapped = new Map(nodes.map(n => [n.id, { id: n.id, name: n.name + (n.type === "BUTTON" ? "（按钮）" : ""), selectable: n.type !== "DIR", children: [] } as PickerNode]))
  const roots: PickerNode[] = []
  for (const node of nodes) {
    const current = mapped.get(node.id)!
    const parent = node.parentId ? mapped.get(node.parentId) : undefined
    if (parent) parent.children!.push(current)
    else roots.push(current)
  }
  return roots
}
export default function InterfaceCatalogPage() {
  const client = useQueryClient()
  const permissions = usePermissionsQuery()
  const canWrite = permissions.data?.permissions.includes("system:interface:write") ?? false
  const applications = useQuery({ queryKey: ["interface-catalog", "applications"], queryFn: async () => asArray<ApplicationRecord>(await applicationsApi.list()).filter(a => a.status === "ENABLED"), retry: false })
  const [appId, setAppId] = useState("")
  const activeApp = applications.data?.find(a => a.id === appId)?.id ?? applications.data?.[0]?.id ?? ""
  const catalog = useQuery({ queryKey: ["interface-catalog", activeApp, "operations"], queryFn: ({ signal }) => interfaceCatalogApi.catalog(activeApp, signal), enabled: !!activeApp, retry: false })
  const tree = useQuery({ queryKey: ["interface-catalog", activeApp, "tree"], queryFn: ({ signal }) => interfaceCatalogApi.tree(activeApp, signal), enabled: !!activeApp, retry: false })
  const [selection, setSelection] = useState(ALL_INTERFACES)
  const [search, setSearch] = useState("")
  const [dialog, setDialog] = useState<{ appId: string; operation: InterfaceOperation | null } | null>(null)
  const [draft, setDraft] = useState<Draft>(emptyDraft())
  const [deleting, setDeleting] = useState<InterfaceOperation | null>(null)
  const [message, setMessage] = useState("")
  const [formError, setFormError] = useState("")
  const nodes = tree.data?.nodes ?? []
  const operations = catalog.data?.operations ?? []
  const pickerNodes = useMemo(() => pickerTree(tree.data?.nodes ?? []), [tree.data])
  const rows = interfacesForMenu(operations, nodes, selection).filter(o => `${o.name} ${o.remarks ?? ""} ${o.operationCode} ${o.endpoint.method} ${o.endpoint.routeTemplate}`.toLowerCase().includes(search.trim().toLowerCase()))
  const selectedMenu = nodes.find(n => n.id === selection)
  const refresh = () => client.invalidateQueries({ queryKey: ["interface-catalog"] })
  const openEditor = (operation: InterfaceOperation | null) => {
    setFormError("")
    setDialog({ appId: activeApp, operation })
    setDraft(operation ? {
      menuId: operation.menuReferences.find(r => r.primary)?.menuId ?? operation.menuReferences[0]?.menuId ?? "",
      sharedMenuIds: operation.menuReferences.filter(r => !r.primary).map(r => r.menuId),
      name: operation.name, remarks: operation.remarks ?? "", method: operation.endpoint.method, routeTemplate: operation.endpoint.routeTemplate,
      operationCode: operation.operationCode, variantKey: operation.variantKey, functionRequirement: operation.functionRequirement,
      status: operation.status,
    } : emptyDraft(selectedMenu?.type !== "DIR" ? selectedMenu?.id : ""))
  }
  const save = useMutation({
    mutationFn: async () => {
      if (!dialog) throw new Error("编辑窗口已关闭")
      const body: InterfaceRegistration = { applicationId: dialog.appId, menuId: draft.menuId, name: draft.name.trim(), remarks: draft.remarks?.trim() ?? "", method: draft.method, routeTemplate: draft.routeTemplate.trim(), operationCode: draft.operationCode.trim(), variantKey: draft.variantKey.trim(), functionRequirement: draft.functionRequirement?.trim() }
      if (dialog.operation) return interfaceCatalogApi.update(dialog.operation.id, { registration: body, status: draft.status, references: [draft.menuId, ...draft.sharedMenuIds.filter(id => id !== draft.menuId)].map((menuId, i) => ({ menuId, primary: i === 0, sortOrder: i })) })
      return interfaceCatalogApi.register(body)
    },
    onSuccess: async () => { setDialog(null); setMessage("接口已保存"); await refresh() },
    onError: (error) => setFormError(error.message),
  })
  const remove = useMutation({
    mutationFn: () => { if (!deleting) throw new Error("未选择接口"); return interfaceCatalogApi.remove(deleting.id) },
    onSuccess: async () => { setDeleting(null); setMessage("接口已删除"); await refresh() },
    onError: (error) => setFormError(error.message),
  })
  const native = dialog?.operation?.operationCode.startsWith("native-") ?? false
  const invalid = !draft.menuId || !draft.name.trim() || !draft.routeTemplate.trim() || !draft.operationCode.trim() || !draft.variantKey.trim()
  function menuBranch(parent: string | null, ancestors: string[] = []): React.ReactNode {
    return nodes.filter(n => (n.parentId && nodes.some(p => p.id === n.parentId) ? n.parentId : null) === parent && !ancestors.includes(n.id)).map(n => {
      const children = nodes.some(c => c.parentId === n.id)
      const count = interfacesForMenu(operations, nodes, n.id).length
      const label = <button type="button" onClick={() => setSelection(n.id)} aria-pressed={selection === n.id} className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-2 text-left text-sm hover:bg-muted aria-pressed:bg-primary/10 aria-pressed:font-medium aria-pressed:text-primary"><span className="truncate">{n.name}{n.type === "BUTTON" ? "（按钮）" : ""}</span><span className="ml-auto text-xs tabular-nums text-muted-foreground">{count}</span></button>
      return children ? <details key={n.id} open className="group/menu"><summary className="flex list-none items-center gap-1 [&::-webkit-details-marker]:hidden"><ChevronRight className="size-3.5 shrink-0 cursor-pointer transition-transform group-open/menu:rotate-90" />{label}</summary><div className="ml-2 border-l pl-3">{menuBranch(n.id, [...ancestors, n.id])}</div></details> : <div key={n.id} className="pl-4">{label}</div>
    })
  }
  return <div className="space-y-5">
    <PageHeader title="接口管理" description="按菜单查看接口，登记 HTTP 端点、业务操作与菜单引用。" icon={<Webhook className="size-5" />} />
    <div className="flex flex-wrap items-center gap-3 rounded-xl border bg-card px-4 py-3">
      <label className="flex items-center gap-2 text-sm">应用<select aria-label="接口所属应用" className={selectClass} value={activeApp} disabled={save.isPending || remove.isPending} onChange={e => { setAppId(e.target.value); setSelection(ALL_INTERFACES); setSearch(""); setMessage("") }}>{applications.data?.map(a => <option key={a.id} value={a.id}>{a.name}（{a.code}）</option>)}</select></label>
      <Badge variant="outline">共 {operations.length} 个接口</Badge>
      {canWrite && <Button className="ml-auto" size="sm" disabled={!activeApp || tree.isPending} onClick={() => openEditor(null)}><Plus className="mr-1 size-4" />新增接口</Button>}
    </div>
    {message && <p role="status" className="text-sm text-muted-foreground">{message}</p>}
    {applications.isError && <ErrorState message={applications.error.message} onRetry={() => applications.refetch()} />}
    {catalog.isError && <ErrorState message={catalog.error.message} onRetry={() => catalog.refetch()} />}
    {tree.isError && <ErrorState message={tree.error.message} onRetry={() => tree.refetch()} />}
    <div className="grid items-start gap-5 lg:grid-cols-[280px_minmax(0,1fr)]">
      <nav aria-label="接口菜单树" className="rounded-xl border bg-card p-3 lg:sticky lg:top-4">
        <h2 className="mb-3 flex items-center gap-2 border-b px-2 pb-3 font-semibold"><FolderTree className="size-4 text-primary" />菜单目录</h2>
        <div className="max-h-[calc(100vh-270px)] overflow-y-auto pr-1">
          {[[ALL_INTERFACES, "全部接口", operations.length], [UNASSIGNED_INTERFACES, "未归属", operations.filter(o => !o.menuReferences.length).length]].map(([id, label, count]) => <button type="button" key={id} aria-pressed={selection === id} onClick={() => setSelection(String(id))} className="mb-1 flex w-full items-center justify-between rounded-md px-3 py-2 text-left text-sm hover:bg-muted aria-pressed:bg-primary/10 aria-pressed:font-medium aria-pressed:text-primary"><span>{label}</span><span className="text-xs tabular-nums">{count}</span></button>)}
          <div className="mt-2 border-t pt-2">{menuBranch(null)}</div>
        </div>
      </nav>
      <section className="min-w-0 rounded-xl border bg-card" aria-label="菜单接口列表">
        <div className="flex flex-wrap items-center gap-3 border-b p-4"><div><h2 className="font-semibold">{selectedMenu?.name ?? (selection === UNASSIGNED_INTERFACES ? "未归属接口" : "全部接口")}</h2><p className="mt-1 text-xs text-muted-foreground">{rows.length} 个接口{selectedMenu ? " · 包含下级菜单及共享引用" : ""}</p></div><div className="relative ml-auto"><Search className="absolute left-2.5 top-2.5 size-4 text-muted-foreground" /><Input aria-label="搜索接口" placeholder="搜索名称、备注、路径或编号" className="w-64 pl-9" value={search} onChange={e => setSearch(e.target.value)} /></div></div>
        <div className="overflow-x-auto"><table className="w-full text-left text-sm"><thead className="bg-muted/40 text-xs text-muted-foreground"><tr><th className="px-4 py-3 font-medium">接口名称 / 请求路径</th><th className="min-w-52 px-4 py-3 font-medium">备注</th><th className="px-4 py-3 font-medium">状态</th>{canWrite && <th className="px-4 py-3 text-right font-medium">操作</th>}</tr></thead><tbody className="divide-y">
          {rows.map(o => <tr key={o.id} className="align-top hover:bg-muted/20"><td className="px-4 py-4"><p className="font-medium">{o.name}</p><div className="mt-2 flex items-center gap-2"><Badge variant="outline">{o.endpoint.method}</Badge><code className="break-all text-xs text-muted-foreground">{o.endpoint.routeTemplate}</code></div><p className="mt-2 text-xs text-muted-foreground">{o.menuReferences.map(r => r.name + (r.primary ? "（主）" : "")).join("、") || "未归属"}</p></td><td className="max-w-sm whitespace-pre-wrap break-words px-4 py-4 text-xs leading-6 text-muted-foreground">{o.remarks || "—"}</td><td className="px-4 py-4"><Badge variant={o.status === "ENABLED" ? "outline" : "secondary"}>{o.status === "ENABLED" ? "启用" : "停用"}</Badge></td>{canWrite && <td className="whitespace-nowrap px-4 py-3 text-right"><Button size="sm" variant="ghost" onClick={() => openEditor(o)}><Pencil className="mr-1 size-3.5" />编辑</Button><Button size="sm" variant="ghost" className="text-destructive hover:text-destructive" onClick={() => { setFormError(""); setDeleting(o) }}><Trash2 className="mr-1 size-3.5" />删除</Button></td>}</tr>)}
        </tbody></table></div>
        {!rows.length && <p role="status" className="px-5 py-12 text-center text-sm text-muted-foreground">{catalog.isPending ? "正在读取接口…" : "当前菜单下暂无匹配接口。"}</p>}
      </section>
    </div>
    <Dialog open={!!dialog} onOpenChange={open => { if (!open && !save.isPending) setDialog(null) }}><DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-2xl"><DialogHeader><DialogTitle>{dialog?.operation ? "编辑接口" : "新增接口"}</DialogTitle><DialogDescription>选择菜单归属并填写接口信息。</DialogDescription></DialogHeader>
      <form onSubmit={e => { e.preventDefault(); if (!invalid) save.mutate() }} className="space-y-4"><fieldset disabled={save.isPending} className="space-y-4">
        <label className="grid gap-2 text-sm">主归属菜单<EntityTreePicker nodes={pickerNodes} value={draft.menuId || null} ariaLabel="接口主归属菜单" placeholder="选择页面或按钮" onSelect={id => setDraft({ ...draft, menuId: id ?? "", sharedMenuIds: draft.sharedMenuIds.filter(v => v !== id) })} /></label>
        {dialog?.operation && <div className="space-y-2 text-sm"><span>共享引用菜单</span><div className="flex flex-wrap gap-2">{draft.sharedMenuIds.map(id => <Badge variant="secondary" key={id}>{nodes.find(n => n.id === id)?.name ?? "菜单"}<button type="button" aria-label="移除共享引用" className="ml-1" onClick={() => setDraft({ ...draft, sharedMenuIds: draft.sharedMenuIds.filter(v => v !== id) })}><X className="size-3" /></button></Badge>)}</div><EntityTreePicker nodes={pickerNodes} value={null} ariaLabel="添加共享引用" placeholder="添加引用页面或按钮" onSelect={id => { if (id && id !== draft.menuId && !draft.sharedMenuIds.includes(id)) setDraft({ ...draft, sharedMenuIds: [...draft.sharedMenuIds, id] }) }} /></div>}
        <label className="grid gap-2 text-sm">接口名称<Input required maxLength={100} placeholder="例如：查询客户列表、创建客户" value={draft.name} onChange={e => setDraft({ ...draft, name: e.target.value })} /></label>
        <label className="grid gap-2 text-sm">备注<Textarea rows={3} maxLength={1000} value={draft.remarks ?? ""} placeholder="说明接口用途、参数条件或注意事项，例如：POST 查询接口，不会新增客户。" onChange={e => setDraft({ ...draft, remarks: e.target.value })} /><span className="text-xs text-muted-foreground">最多1000字，用于区分查询、创建、预览、发布等操作。</span></label>
        <div className="grid gap-4 sm:grid-cols-[120px_1fr]"><label className="grid gap-2 text-sm">请求方法<select className={selectClass} disabled={native} value={draft.method} onChange={e => setDraft({ ...draft, method: e.target.value })}>{methods.map(m => <option key={m}>{m}</option>)}</select></label><label className="grid gap-2 text-sm">请求路径<Input required disabled={native} value={draft.routeTemplate} placeholder="/api/orders/{id}" onChange={e => setDraft({ ...draft, routeTemplate: e.target.value })} /></label></div>
        <div className="grid gap-4 sm:grid-cols-2"><label className="grid gap-2 text-sm">操作编号<Input required disabled={native} value={draft.operationCode} onChange={e => setDraft({ ...draft, operationCode: e.target.value })} /></label><label className="grid gap-2 text-sm">业务变体<Input required disabled={native} value={draft.variantKey} onChange={e => setDraft({ ...draft, variantKey: e.target.value })} /></label></div>
        {native && <p className="text-xs text-muted-foreground">原生接口的方法、路径、操作编号和业务变体由代码维护。</p>}
        <label className="grid gap-2 text-sm">功能权限要求<Input value={draft.functionRequirement ?? ""} placeholder="可选，例如 system:user" onChange={e => setDraft({ ...draft, functionRequirement: e.target.value })} /></label>
        {dialog?.operation && <label className="grid gap-2 text-sm">状态<select className={selectClass} value={draft.status} onChange={e => setDraft({ ...draft, status: e.target.value as Draft["status"] })}><option value="ENABLED">启用</option><option value="DISABLED">停用</option></select></label>}
      </fieldset>{formError && <p role="alert" className="text-sm text-destructive">{formError}</p>}<DialogFooter><Button type="button" variant="outline" disabled={save.isPending} onClick={() => setDialog(null)}>取消</Button><Button type="submit" disabled={invalid || save.isPending}>{save.isPending ? "保存中…" : "保存接口"}</Button></DialogFooter></form>
    </DialogContent></Dialog>
    <Dialog open={!!deleting} onOpenChange={open => { if (!open && !remove.isPending) setDeleting(null) }}><DialogContent><DialogHeader><DialogTitle>删除接口</DialogTitle><DialogDescription>确认删除「{deleting?.name}」？接口将从接口管理中移除。</DialogDescription></DialogHeader>{formError && <p role="alert" className="text-sm text-destructive">{formError}</p>}<DialogFooter><Button variant="outline" disabled={remove.isPending} onClick={() => setDeleting(null)}>取消</Button><Button variant="destructive" disabled={remove.isPending} onClick={() => remove.mutate()}>{remove.isPending ? "删除中…" : "确认删除"}</Button></DialogFooter></DialogContent></Dialog>
  </div>
}
