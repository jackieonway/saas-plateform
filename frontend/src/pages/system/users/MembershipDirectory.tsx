import * as React from "react"
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query"
import { Eye, Loader2, Pencil, Plus, RefreshCw, Search, Shield, Trash2, UserCheck, UserX } from "lucide-react"
import { membershipsApi } from "@/api/memberships"
import type { MembershipMemberType, MembershipRecord, MembershipStatus } from "@/api/memberships"
import type { OrgNode, TenantRecord } from "@/api/types"
import { tenantsApi } from "@/api/tenants"
import { organizationsApi } from "@/api/organizations"
import { asArray, asPage } from "@/lib/api"
import { formatDateTime, useDebounced } from "@/lib/format"
import { usePermissionsQuery } from "@/hooks/use-auth-data"
import { useAuthStore } from "@/stores/auth"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from "@/components/ui/dialog"
import { Badge } from "@/components/ui/badge"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { EntityTreePicker, flattenPicker, type PickerNode } from "@/components/EntityTreePicker"
import { DataPagination } from "@/components/DataPagination"
import { CopyButton } from "@/components/CopyButton"
import { EmptyState, ErrorState, TableSkeleton } from "@/components/states"
import { MembershipActionDialog, type MembershipAction } from "./MembershipActionDialog"
import { currentEmployeeMutationBlockedReason, membershipWriteBlockedReason } from "./membership-model"

export function MembershipDirectory({ memberType, onManageEmployee, onManageResponsibility }: { memberType: MembershipMemberType; onManageEmployee: (member: MembershipRecord, action: "relations", organizations: PickerNode[]) => void; onManageResponsibility?: (member: MembershipRecord) => void }) {
  const queryClient = useQueryClient()
  const namespace = useAuthStore(state => state.contextKey)
  const relationScope = useAuthStore(state => JSON.stringify([state.sessionId, state.contextKey, state.contextEpoch]))
  const currentMembershipId = useAuthStore(state => state.identity?.membershipId)
  const permissions = usePermissionsQuery()
  const canManageResponsibility = memberType === "CUSTOMER" && !!onManageResponsibility && permissions.isSuccess && permissions.data.permissions.includes("system:customer:write")
  const [page, setPage] = React.useState(1)
  const [size, setSize] = React.useState(10)
  const [orgFilter, setOrgFilter] = React.useState<string | null>(null)
  const [keyword, setKeyword] = React.useState("")
  const debounced = useDebounced(keyword, 300)
  const [detail, setDetail] = React.useState<MembershipRecord | null>(null)
  const [statusFilter, setStatusFilter] = React.useState<MembershipStatus | "ALL">("ALL")
  const [action, setAction] = React.useState<MembershipAction | null>(null)
  const capabilitiesQuery = useQuery({
    queryKey: ["membership-capabilities", relationScope],
    queryFn: ({ signal }) => membershipsApi.capabilities(signal),
    enabled: !!namespace,
    retry: 1,
    staleTime: 0,
  })
  const tenantsQuery = useQuery({
    queryKey: ["membership-tenants", namespace],
    queryFn: async () => asPage<TenantRecord>(await tenantsApi.options()).records,
    enabled: !!namespace,
    staleTime: 60_000,
    retry: 1,
  })
  const tenants = tenantsQuery.data ?? []
  const trees = useQueries({ queries: tenants.map(tenant => ({
    queryKey: ["membership-org-tree", namespace, tenant.id],
    queryFn: async () => asArray<OrgNode>(await organizationsApi.tree(tenant.id)),
    enabled: !!namespace,
    staleTime: 60_000,
    retry: 1,
  })) })
  const organizations: PickerNode[] = trees.flatMap((query, index) => (query.data ?? []).map(org => ({ ...org, name: `${tenants[index]?.name ?? ""} / ${org.name}` })))
  const orgNames = new Map(flattenPicker(organizations).map(org => [org.id, org.name]))
  const query = useQuery({
    queryKey: ["memberships", namespace, memberType, page, size, orgFilter, debounced, statusFilter],
    queryFn: ({ signal }) => membershipsApi.list({ memberType, page, size, organizationId: orgFilter ?? undefined, keyword: debounced, status: statusFilter === "ALL" ? undefined : statusFilter }, signal),
    enabled: !!namespace,
    retry: 1,
  })
  React.useEffect(() => { setPage(1) }, [memberType, orgFilter, debounced, statusFilter, size])
  React.useEffect(() => {
    if (query.isSuccess && query.data && query.data.total > 0 && query.data.records.length === 0 && page > 1) setPage(Math.ceil(query.data.total / size))
  }, [query.isSuccess, query.data, page, size])
  const capabilities = capabilitiesQuery.isSuccess && !capabilitiesQuery.isFetching ? capabilitiesQuery.data : undefined
  const relationCapability = capabilities?.employeeRelations
  const relationMode = relationCapability?.enabled === true
  const canReadRelations = relationCapability?.canReadDepartments || relationCapability?.canReadPositions || capabilities?.canAssignRoles
  const canWriteMembers = (memberType === "EMPLOYEE" ? capabilities?.employee.canWrite : capabilities?.customer.canWrite) === true
  const createGate = membershipWriteBlockedReason(capabilities, "create", memberType)
  const records = query.data?.records ?? []
  const invalidate = () => {
    for (const name of ["memberships", "membership-detail", "membership-counterpart", "users", "user-memberships", "user-roles", "profile", "permissions", "auth-menus"]) void queryClient.invalidateQueries({ queryKey: [name] })
  }
  const openStatus = (member: MembershipRecord) => setAction({ kind: "status", source: member, nextStatus: member.status === "ENABLED" ? "DISABLED" : "ENABLED" })

  return <div className="space-y-4">
    <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">{memberType === "EMPLOYEE" ? "员工成员" : "客户成员"}<span className="ml-2 text-sm font-normal tabular-nums text-muted-foreground">{query.data?.total ?? 0} 条关系</span></h2>
        <p className="text-sm text-muted-foreground">{memberType === "EMPLOYEE" ? "按具体员工成员维护组织资格；角色与岗位只属于员工关系。" : "客户与员工分别展示和启停。客户成员不会获得员工角色、部门或岗位。"}</p>
      </div>
      {canWriteMembers && <Button disabled={!!createGate} title={createGate ?? undefined} onClick={() => setAction({ kind: "create", memberType })}><Plus className="size-4" />新建{memberType === "EMPLOYEE" ? "员工" : "客户"}</Button>}
    </div>
    <div className="flex flex-col gap-2 rounded-lg border bg-muted/20 px-3 py-2.5 text-xs text-muted-foreground sm:flex-row sm:items-center sm:justify-between">
      <span>{createGate || "停用或删除仅影响所选组织的这条成员关系。"}</span>
      <span className="shrink-0">账号状态在“账号安全管理”中独立维护。</span>
    </div>
    {capabilitiesQuery.isError && <ErrorState message="无法读取成员写入能力，所有生命周期操作暂不可用" onRetry={() => capabilitiesQuery.refetch()} />}
    <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
      <div className="relative sm:w-64"><Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" /><Input value={keyword} onChange={event => setKeyword(event.target.value)} placeholder="搜索姓名 / 账号 / 电话" aria-label="搜索成员" className="pl-9" /></div>
      <EntityTreePicker nodes={organizations} value={orgFilter} onSelect={setOrgFilter} placeholder="按组织筛选" className="sm:w-64" ariaLabel="成员组织筛选" />
      <Select value={statusFilter} onValueChange={value => setStatusFilter(value as MembershipStatus | "ALL")}><SelectTrigger aria-label="成员状态筛选" className="sm:w-36"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">全部状态</SelectItem><SelectItem value="ENABLED">已启用</SelectItem><SelectItem value="DISABLED">已停用</SelectItem></SelectContent></Select>
      <Button variant="ghost" size="icon" className="sm:ml-auto" aria-label="刷新成员与写入能力" onClick={() => { void query.refetch(); void capabilitiesQuery.refetch() }} disabled={query.isFetching || capabilitiesQuery.isFetching}>{query.isFetching ? <Loader2 className="size-4 animate-spin" /> : <RefreshCw className="size-4" />}</Button>
    </div>
    {tenantsQuery.isError || trees.some(tree => tree.isError) ? <p role="status" className="text-xs text-muted-foreground">部分组织名称暂时无法读取；列表仍显示服务器返回的精确组织 ID。</p> : null}
    <div className="overflow-hidden rounded-xl border bg-card">
      {query.isLoading ? <div className="p-2"><TableSkeleton cols={memberType === "EMPLOYEE" ? 6 : 5} /></div> : query.isError ? <ErrorState className="m-2 border-0 bg-transparent" message={query.error instanceof Error ? query.error.message : undefined} onRetry={() => query.refetch()} /> : records.length === 0 ? <EmptyState title={`暂无${memberType === "EMPLOYEE" ? "员工" : "客户"}成员`} description="当前筛选范围内没有对应类型的成员关系" /> : <div className="overflow-x-auto"><Table className="min-w-[760px]">
        <TableHeader><TableRow><TableHead className="pl-4">账号 / 具体成员</TableHead><TableHead>组织</TableHead><TableHead>身份与状态</TableHead>{memberType === "EMPLOYEE" && <TableHead>岗位</TableHead>}<TableHead>更新时间</TableHead><TableHead className="pr-4 text-right">成员操作</TableHead></TableRow></TableHeader>
        <TableBody>{records.map(member => {
          const self = currentEmployeeMutationBlockedReason(member, currentMembershipId)
          const stateGate = membershipWriteBlockedReason(capabilities, "status", member.memberType) || self
          const deleteGate = membershipWriteBlockedReason(capabilities, "delete", member.memberType) || self
          return <TableRow key={member.id} data-membership-id={member.id} data-member-type={member.memberType} data-identity-version={member.identityVersion}>
            <TableCell className="pl-4"><div className="max-w-[19rem] space-y-1"><button className="text-left font-medium hover:text-primary hover:underline" onClick={() => setDetail(member)}>{member.realName || member.username}</button><p className="text-xs text-muted-foreground">@{member.username}{member.phone && ` · ${member.phone}`}</p></div></TableCell>
            <TableCell><p className="max-w-48 truncate text-sm" title={member.organizationId}>{orgNames.get(member.organizationId) ?? member.organizationId}</p></TableCell>
            <TableCell><div className="flex flex-wrap items-center gap-1.5"><Badge variant={member.memberType === "EMPLOYEE" ? "secondary" : "outline"}>{member.memberType === "EMPLOYEE" ? "员工" : "客户"}</Badge><span className={member.status === "ENABLED" ? "text-xs text-emerald-700 dark:text-emerald-400" : "text-xs text-muted-foreground"}>{member.status === "ENABLED" ? "已启用" : "已停用"}</span><span className="font-mono text-xs text-muted-foreground">v{member.identityVersion}</span></div></TableCell>
            {memberType === "EMPLOYEE" && <TableCell className="max-w-32 truncate text-xs text-muted-foreground">{relationMode ? "见员工关联" : member.position || "—"}</TableCell>}
            <TableCell className="whitespace-nowrap text-xs text-muted-foreground">{formatDateTime(member.updatedAt)}</TableCell>
            <TableCell className="pr-4"><div className="flex flex-wrap justify-end gap-1">
              <Button variant="ghost" size="sm" onClick={() => setDetail(member)}><Eye className="size-3.5" />资料</Button>
              {member.memberType === "EMPLOYEE" && member.status === "ENABLED" && relationMode && canReadRelations && <Button variant="ghost" size="sm" onClick={() => onManageEmployee(member, "relations", organizations)} title="员工关联"><Pencil className="size-3.5" />关系</Button>}
              {member.memberType === "CUSTOMER" && member.status === "ENABLED" && canManageResponsibility && <Button variant="ghost" size="sm" onClick={() => onManageResponsibility!(member)} title="维护当前负责员工"><Shield className="size-3.5" />负责人</Button>}
              {canWriteMembers && <Button variant="ghost" size="sm" disabled={!!stateGate} title={stateGate ?? undefined} onClick={() => openStatus(member)}>{member.status === "ENABLED" ? <UserX className="size-3.5" /> : <UserCheck className="size-3.5" />}{member.status === "ENABLED" ? "停用" : "启用"}</Button>}
              {canWriteMembers && <Button variant="ghost" size="sm" className="text-destructive hover:text-destructive" disabled={!!deleteGate} title={deleteGate ?? undefined} onClick={() => setAction({ kind: "delete", source: member })}><Trash2 className="size-3.5" />删除</Button>}
            </div></TableCell>
          </TableRow>
        })}</TableBody>
      </Table></div>}
      {!!query.data?.total && <div className="border-t px-4 py-3"><DataPagination page={page} size={size} total={query.data.total} onPageChange={setPage} onSizeChange={setSize} /></div>}
    </div>
    {action && <MembershipActionDialog key={`${namespace}:${action.kind}:${action.kind === "create" ? action.memberType : action.source.id}`} action={action} namespace={namespace} capabilities={capabilities} organizations={organizations} onClose={() => setAction(null)} onSaved={invalidate} />}
    <Dialog open={!!detail} onOpenChange={open => !open && setDetail(null)}><DialogContent><DialogHeader><DialogTitle>{detail?.realName || detail?.username}的成员资料</DialogTitle><DialogDescription>所属组织：{detail && (orgNames.get(detail.organizationId) ?? detail.organizationId)}</DialogDescription></DialogHeader>{detail && <div className="space-y-3 text-sm"><p>账号：{detail.username}</p><p>电话：{detail.phone || "—"}</p><p>邮箱：{detail.email || "—"}</p><p>成员状态：{detail.status === "ENABLED" ? "已启用" : "已停用"}</p>{detail.memberType === "EMPLOYEE" && !relationMode && <p>岗位：{detail.position || "—"}</p>}<details className="text-xs text-muted-foreground"><summary className="cursor-pointer">查看成员标识</summary><p className="mt-2 flex items-center gap-2 break-all">{detail.id}<CopyButton text={detail.id} size="icon" className="size-6" /></p></details></div>}</DialogContent></Dialog>
  </div>
}
