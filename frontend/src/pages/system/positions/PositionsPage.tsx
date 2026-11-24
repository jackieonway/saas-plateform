import { PositionPolicies } from "../data-policies/PositionPolicies"
import { usePolicyScope } from "../data-policies/usePolicyOperation"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import * as React from "react"
import { useQuery, useQueryClient } from "@tanstack/react-query"
import { Loader2, Pencil, Plus, Search, Trash2, UserCog } from "lucide-react"
import { positionsApi, type PositionPayload, type PositionRecord } from "@/api/positions"
import { useAuthStore } from "@/stores/auth"
import type { DepartmentOrgNode } from "@/api/types"
import { PageHeader } from "@/components/layout/PageHeader"
import { EntityTreePicker } from "@/components/EntityTreePicker"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { Label } from "@/components/ui/label"
import { Badge } from "@/components/ui/badge"
import { Switch } from "@/components/ui/switch"
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from "@/components/ui/dialog"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { ConfirmDialog } from "@/components/ConfirmDialog"
import { EmptyState, ErrorState, TableSkeleton } from "@/components/states"
import { toast } from "sonner"

function findOrganization(nodes: DepartmentOrgNode[], id: string): DepartmentOrgNode | undefined {
  for (const node of nodes) {
    if (node.id === id) return node
    const child = findOrganization(node.children ?? [], id)
    if (child) return child
  }
}
const emptyForm = (organizationId: string): PositionPayload => ({ organizationId, name: "", code: "", description: "", sortOrder: 0, status: "ENABLED" })

export default function PositionsPage() {
  const namespace = useAuthStore(state => state.contextKey)
  const scope = usePolicyScope()
  return <PositionDirectory key={`${namespace}:${scope}`} />
}

function PositionDirectory() {
  const queryClient = useQueryClient()
  const namespace = useAuthStore(state => state.contextKey)
  const profile = useAuthStore(state => state.profile)
  const root = profile?.organization
  const [selection, setSelection] = React.useState<string | null>(null)
  const orgs = useQuery({ queryKey: ["position-organizations", namespace], queryFn: ({ signal }) => positionsApi.organizations(signal), enabled: !!namespace, staleTime: 30_000, retry: 1 })
  // 当前会话组织是选择器根节点，任何缓存或 URL 都不能扩大到上级。
  const tree: DepartmentOrgNode[] = root ? [findOrganization(orgs.data ?? [], root.id) ?? { ...root, code: "", children: [] }] : []
  const organization = selection ? findOrganization(tree, selection) ?? tree[0] : tree[0]
  const organizationId = organization?.id ?? ""
  const [policyPosition, setPolicyPosition] = React.useState<PositionRecord | null>(null)
  const permissions = usePermissionsQuery()
  const canReadPolicies = permissions.isSuccess && permissions.data.permissions.includes("system:data-policy:read")
  const [keyword, setKeyword] = React.useState("")
  const query = useQuery({ queryKey: ["positions", namespace, organizationId], queryFn: ({ signal }) => positionsApi.list(organizationId, signal), enabled: !!namespace && !!organizationId, staleTime: 0, retry: 1 })
  const [editor, setEditor] = React.useState<{ id: string | null; form: PositionPayload; error: string | null } | null>(null)
  const [deleting, setDeleting] = React.useState<PositionRecord | null>(null)
  const [saving, setSaving] = React.useState(false)
  const writing = React.useRef(false)
  const activeOrganization = React.useRef(organizationId)
  activeOrganization.current = organizationId
  const alive = React.useRef(true)
  React.useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  const fresh = (org: string) => alive.current && activeOrganization.current === org && useAuthStore.getState().contextKey === namespace
  const refresh = async (org: string) => {
    await Promise.all(["positions", "position-options", "memberships", "users", "user-memberships"].map(name => queryClient.invalidateQueries({ queryKey: [name] })))
    return fresh(org)
  }
  const write = async (org: string, operation: () => Promise<unknown>, message: string, close?: () => void) => {
    if (writing.current || !fresh(org)) return
    writing.current = true; setSaving(true)
    try {
      await operation()
      if (await refresh(org)) { toast.success(message); close?.() }
    } catch (error) {
      if (fresh(org)) {
        const message = error instanceof Error ? error.message : "操作失败"
        if (editor) setEditor(current => current ? { ...current, error: message } : null)
        else toast.error(message)
      }
    } finally { writing.current = false; if (alive.current) setSaving(false) }
  }
  const save = () => {
    if (!editor) return
    const form = { ...editor.form, name: editor.form.name.trim(), code: editor.form.code.trim() }
    if (!form.name || form.name.length > 50 || !/^[A-Za-z0-9_-]{1,32}$/.test(form.code) || !Number.isInteger(form.sortOrder) || form.sortOrder < 0 || form.sortOrder > 9999) {
      setEditor({ ...editor, error: "请填写岗位名称、有效编码和 0～9999 的整数排序" }); return
    }
    void write(form.organizationId, () => editor.id ? positionsApi.update(editor.id, form) : positionsApi.create(form), editor.id ? "岗位已更新" : "岗位已新增", () => setEditor(null))
  }
  const positions = (query.data ?? []).filter(position => position.organizationId === organizationId)
  const rows = positions.filter(position => !keyword.trim() || `${position.name} ${position.code}`.toLowerCase().includes(keyword.trim().toLowerCase()))
  const changeOrganization = (id: string | null) => { if (!saving && id && findOrganization(tree, id)) { setPolicyPosition(null); setSelection(id); setEditor(null); setDeleting(null); setKeyword("") } }
  return <div className="space-y-5">
    <PageHeader title="岗位管理" description="维护组织内的岗位，供员工部门岗位分配时选择。" icon={<UserCog className="size-5" />} actions={<Button disabled={!organizationId || saving} onClick={() => setEditor({ id: null, form: emptyForm(organizationId), error: null })}><Plus className="size-4" />新增岗位</Button>} />
    <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
      <EntityTreePicker nodes={tree} value={organizationId || null} onSelect={changeOrganization} allowClear={false} disabled={!root || saving || orgs.isLoading} className="sm:w-64" placeholder="选择组织" ariaLabel="岗位所属组织" />
      <div className="relative sm:w-64"><Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" /><Input value={keyword} onChange={event => setKeyword(event.target.value)} placeholder="搜索岗位名称 / 编码" aria-label="搜索岗位" className="pl-9" /></div>
      <p className="text-xs text-muted-foreground sm:ml-auto">{positions.length} 个岗位</p>
    </div>
    {orgs.isError && <ErrorState message="下级组织加载失败，可继续查看当前组织岗位" onRetry={() => orgs.refetch()} />}
    <div className="overflow-hidden rounded-xl border bg-card">
      <div className="border-b bg-muted/20 px-4 py-3 text-sm"><span className="font-medium">{organization?.name ?? "正在加载组织"}</span><span className="ml-3 text-xs text-muted-foreground">停用岗位后，原员工分配保留，新增分配不再可选。</span></div>
      {!organizationId || query.isLoading ? <TableSkeleton cols={6} /> : query.isError ? <ErrorState message={query.error.message} onRetry={() => query.refetch()} /> : rows.length === 0 ? <EmptyState title={keyword ? "没有匹配的岗位" : "暂无岗位"} description={keyword ? "调整搜索条件后重试" : "新增岗位后，即可在员工部门岗位中选择。"} /> : <div className="overflow-x-auto"><Table>
        <TableHeader><TableRow><TableHead className="pl-4">岗位名称</TableHead><TableHead>编码</TableHead><TableHead>状态</TableHead><TableHead>员工数</TableHead><TableHead>说明</TableHead><TableHead className="pr-4 text-right">操作</TableHead></TableRow></TableHeader>
        <TableBody>{rows.map(position => <TableRow key={position.id}>
          <TableCell className="pl-4 font-medium">{position.name}</TableCell><TableCell className="font-mono text-xs text-muted-foreground">{position.code}</TableCell>
          <TableCell><Badge variant={position.status === "ENABLED" ? "secondary" : "outline"}>{position.status === "ENABLED" ? "已启用" : "已停用"}</Badge></TableCell>
          <TableCell className="tabular-nums">{position.memberCount}</TableCell><TableCell className="max-w-64 truncate text-muted-foreground" title={position.description}>{position.description || "—"}</TableCell>
          <TableCell className="pr-4"><div className="flex justify-end gap-1">
            {canReadPolicies && <Button variant="ghost" size="sm" disabled={saving} onClick={() => setPolicyPosition(position)}>数据权限</Button>}
            <Button variant="ghost" size="sm" disabled={saving} onClick={() => setEditor({ id: position.id, form: { ...position }, error: null })}><Pencil className="size-3.5" />编辑</Button>
            <Button variant="ghost" size="sm" disabled={saving} onClick={() => void write(position.organizationId, () => positionsApi.update(position.id, { ...position, status: position.status === "ENABLED" ? "DISABLED" : "ENABLED" }), position.status === "ENABLED" ? "岗位已停用" : "岗位已启用")}>{position.status === "ENABLED" ? "停用" : "启用"}</Button>
            <Button variant="ghost" size="sm" className="text-destructive hover:text-destructive" disabled={saving || position.memberCount > 0} title={position.memberCount > 0 ? "请先调整使用此岗位的员工，或停用岗位" : undefined} onClick={() => setDeleting(position)}><Trash2 className="size-3.5" />删除</Button>
          </div></TableCell>
        </TableRow>)}</TableBody>
      </Table></div>}
    </div>
    <Dialog open={!!editor} onOpenChange={open => !open && !saving && setEditor(null)}><DialogContent>
      <DialogHeader><DialogTitle>{editor?.id ? "编辑岗位" : "新增岗位"}</DialogTitle><DialogDescription>所属组织：{organization?.name}。岗位改名会同步更新该组织员工的岗位名称。</DialogDescription></DialogHeader>
      {editor && <div className="space-y-4">
        <div className="grid gap-4 sm:grid-cols-2"><div className="space-y-2"><Label htmlFor="position-name">岗位名称</Label><Input id="position-name" maxLength={50} value={editor.form.name} disabled={saving} onChange={event => setEditor({ ...editor, form: { ...editor.form, name: event.target.value } })} /></div>
          <div className="space-y-2"><Label htmlFor="position-code">岗位编码</Label><Input id="position-code" maxLength={32} value={editor.form.code} disabled={saving} placeholder="如 store-manager" onChange={event => setEditor({ ...editor, form: { ...editor.form, code: event.target.value } })} /></div></div>
        <div className="space-y-2"><Label htmlFor="position-description">说明</Label><Textarea id="position-description" value={editor.form.description} maxLength={255} disabled={saving} onChange={event => setEditor({ ...editor, form: { ...editor.form, description: event.target.value } })} /></div>
        <div className="flex items-center justify-between gap-4"><div className="space-y-2"><Label htmlFor="position-sort">排序</Label><Input id="position-sort" type="number" min={0} max={9999} className="w-28" value={editor.form.sortOrder} disabled={saving} onChange={event => setEditor({ ...editor, form: { ...editor.form, sortOrder: Number(event.target.value) } })} /></div><label className="flex items-center gap-2 text-sm"><Switch checked={editor.form.status === "ENABLED"} disabled={saving} onCheckedChange={checked => setEditor({ ...editor, form: { ...editor.form, status: checked ? "ENABLED" : "DISABLED" } })} />启用岗位</label></div>
        {editor.error && <p role="alert" className="text-sm text-destructive">{editor.error}</p>}
      </div>}
      <DialogFooter><Button variant="outline" disabled={saving} onClick={() => setEditor(null)}>取消</Button><Button disabled={saving} onClick={save}>{saving && <Loader2 className="size-4 animate-spin" />}保存</Button></DialogFooter>
    </DialogContent></Dialog>
    {canReadPolicies && policyPosition?.organizationId === organizationId && <PositionPolicies key={policyPosition.id} position={policyPosition} close={() => setPolicyPosition(null)} />}
    <ConfirmDialog open={!!deleting} onOpenChange={open => !open && !saving && setDeleting(null)} title={`删除岗位“${deleting?.name ?? ""}”？`} description="删除后，该岗位将不再出现在员工岗位选择中。" confirmText="删除" loading={saving} onConfirm={() => deleting && void write(deleting.organizationId, () => positionsApi.remove(deleting.id), "岗位已删除", () => setDeleting(null))} />
  </div>
}
