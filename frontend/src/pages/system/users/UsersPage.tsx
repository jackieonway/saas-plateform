import * as React from "react"
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query"
import { useForm } from "react-hook-form"
import { z } from "zod"
import { zResolver } from "@/lib/form"
import {
  Check,
  Copy,
  Eye,
  KeyRound,
  Loader2,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Shield,
  Trash2,
  UserCheck,
  UserX,
  Users,
  X,
} from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Avatar, AvatarFallback } from "@/components/ui/avatar"
import { Badge } from "@/components/ui/badge"
import { Checkbox } from "@/components/ui/checkbox"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@/components/ui/tabs"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import {
  Form,
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip"
import { ScrollArea } from "@/components/ui/scroll-area"
import { Separator } from "@/components/ui/separator"
import { PageHeader } from "@/components/layout/PageHeader"
import { StatusBadge } from "@/components/StatusBadge"
import { ConfirmDialog } from "@/components/ConfirmDialog"
import { DataPagination } from "@/components/DataPagination"
import { CopyButton } from "@/components/CopyButton"
import { EntityTreePicker, flattenPicker, type PickerNode } from "@/components/EntityTreePicker"
import { PositionSelect } from "@/components/PositionSelect"
import { TableSkeleton, EmptyState, ErrorState } from "@/components/states"
import { TableDensityToggle } from "@/components/TableDensityToggle"
import { ColumnVisibilityDropdown } from "@/components/ColumnVisibilityDropdown"
import { useSyncedKeyword } from "@/hooks/use-synced-keyword"
import { usePageRecovery } from "@/hooks/use-page-recovery"
import { useTableDensity, DENSITY_BODY_CLASS } from "@/hooks/use-table-density"
import { useColumnVisibility, type ColumnDef } from "@/hooks/use-column-visibility"
import { useAuthStore } from "@/stores/auth"
import { usersApi } from "@/api/users"
import { rolesApi } from "@/api/roles"
import { tenantsApi } from "@/api/tenants"
import { organizationsApi } from "@/api/organizations"
import { departmentsApi } from "@/api/departments"
import { asArray, asPage } from "@/lib/api"
import { formatDateTime, formatRelative, generatePassword, useDebounced } from "@/lib/format"
import { telephoneSchema } from "@/lib/contact"
import { toast } from "sonner"
import type { DeptNode, OrgNode, RoleRecord, TenantRecord, UserRecord } from "@/api/types"
import { membershipsApi, type MembershipMemberType, type MembershipRecord } from "@/api/memberships"
import { MembershipDirectory } from "./MembershipDirectory"
import { useAccountOperationRecovery } from "./useAccountOperationRecovery"

const userSchema = z.object({
  username: z
    .string()
    .min(3, "用户名至少 3 位")
    .max(100)
    .refine((value) => /^[a-z0-9_-]+$/i.test(value) || /^\+?\d{6,30}$/.test(value) || z.string().email().safeParse(value).success,
      "请输入用户名、电话或 Email"),
  password: z.string().min(12, "密码至少 12 位").max(64),
  realName: z.string().min(1, "请输入姓名").max(100),
  email: z.string().email("邮箱格式不正确").optional().or(z.literal("")),
  phone: telephoneSchema.optional(),
  gender: z.enum(["MALE", "FEMALE", "UNKNOWN"]),
})
type UserForm = z.infer<typeof userSchema>

/** 用户表列定义:用户/姓名/操作常显,其余列可隐藏(任务书中的「部门/创建时间」列在当前表不存在,以实际列适配) */
const USER_COLUMNS: ColumnDef[] = [
  { key: "username", label: "用户", required: true },
  { key: "realName", label: "姓名", required: true },
  { key: "contact", label: "联系方式" },
  { key: "status", label: "状态" },
  { key: "org", label: "所属组织" },
  { key: "roles", label: "角色" },
  { key: "lastLogin", label: "最后登录" },
  { key: "actions", label: "操作", required: true },
]

type ManagedMembership = UserRecord["memberships"][number] & { memberType?: string; status?: string }
function employeeMemberships(user: UserRecord, enabledOnly = false) {
  return (user.memberships as ManagedMembership[]).filter(member => member.memberType === "EMPLOYEE" && (!enabledOnly || member.status === "ENABLED"))
}

export default function UsersPage() {
  const namespace = useAuthStore(state => state.contextKey)
  return <MemberManagementPage key={`${namespace}:EMPLOYEE`} memberType="EMPLOYEE" />
}

export function MemberManagementPage({ memberType }: { memberType: MembershipMemberType }) {
  const namespace = useAuthStore(state => state.contextKey)
  const platformContext = useAuthStore(state => state.profile?.platformContext === true)
  const queryClient = useQueryClient()
  const [tab, setTab] = React.useState("members")
  const [employeeAction, setEmployeeAction] = React.useState<{ member: MembershipRecord; action: "assignment" | "roles"; organizations: PickerNode[] } | null>(null)
  const capabilities = useQuery({ queryKey: ["membership-capabilities", namespace], queryFn: ({ signal }) => membershipsApi.capabilities(signal), enabled: !!namespace, staleTime: 0, retry: 1 })
  const canManageAccount = platformContext && capabilities.data?.canManageAccount === true
  const canResetPassword = platformContext && capabilities.data?.canResetPassword === true
  const accountAccess = canManageAccount || canResetPassword
  const refresh = () => { for (const name of ["memberships", "users", "user-memberships", "user-roles", "profile", "permissions", "auth-menus"]) void queryClient.invalidateQueries({ queryKey: [name] }) }
  return <div className="space-y-5">
    <PageHeader title={memberType === "EMPLOYEE" ? "员工管理" : "客户管理"} description="按组织维护具体成员；成员资格与全局账号状态分别管理。" icon={<Users className="size-5" />} />
    <Tabs value={tab === "accounts" && !accountAccess ? "members" : tab} onValueChange={setTab}>
      <TabsList><TabsTrigger value="members">{memberType === "EMPLOYEE" ? "员工成员" : "客户成员"}</TabsTrigger>{accountAccess && <TabsTrigger value="accounts"><Shield className="mr-1.5 size-4" />账号安全管理</TabsTrigger>}</TabsList>
      <TabsContent value="members" className="mt-5 space-y-4">
        {accountAccess && <div className="flex flex-col gap-2 rounded-lg border bg-muted/20 px-3 py-2 text-sm sm:flex-row sm:items-center sm:justify-between">
          <p className="text-muted-foreground">{canManageAccount && canResetPassword ? "编辑账号资料、启停账号、退役账号及重置密码，请进入账号安全管理。" : canManageAccount ? "编辑账号资料、启停账号及退役账号，请进入账号安全管理。" : "重置登录密码，请进入账号安全管理。"}</p>
          <Button variant="outline" size="sm" onClick={() => setTab("accounts")}><Shield className="size-4" />管理账号安全</Button>
        </div>}
        <MembershipDirectory memberType={memberType} onManageEmployee={(member, action, organizations) => setEmployeeAction({ member, action, organizations })} />
      </TabsContent>
      {accountAccess && <TabsContent value="accounts" className="mt-5"><UserDirectory memberType={memberType} canManageAccount={canManageAccount} canResetPassword={canResetPassword} /></TabsContent>}
    </Tabs>
    {employeeAction && <EmployeeActionLoader key={`${namespace}:${employeeAction.member.id}:${employeeAction.action}`} {...employeeAction} onClose={() => setEmployeeAction(null)} onSaved={refresh} />}
  </div>
}

function EmployeeActionLoader({ member, action, organizations, onClose, onSaved }: { member: MembershipRecord; action: "assignment" | "roles"; organizations: PickerNode[]; onClose: () => void; onSaved: () => void }) {
  const namespace = useAuthStore(state => state.contextKey)
  const query = useQuery({ queryKey: ["users", "member-action", namespace, member.userId], queryFn: async () => {
    const result = asPage<UserRecord>(await usersApi.list({ memberType: "EMPLOYEE", userId: member.userId, size: 1 }))
    const user = result.records.find(candidate => candidate.id === member.userId)
    if (!user) throw new Error("员工账号已不在当前管理范围，请刷新成员列表")
    return user
  }, staleTime: 0, retry: 1 })
  if (!query.isSuccess) return <Dialog open onOpenChange={open => !open && onClose()}><DialogContent><DialogHeader><DialogTitle>读取员工资料</DialogTitle><DialogDescription>重新确认该员工的组织与角色范围。</DialogDescription></DialogHeader>{query.isError ? <ErrorState message={query.error.message} onRetry={() => query.refetch()} /> : <div className="flex items-center gap-2 py-6 text-sm text-muted-foreground"><Loader2 className="size-4 animate-spin" />正在读取…</div>}</DialogContent></Dialog>
  return action === "assignment" ? <MembershipDialog user={query.data} allOrgTree={organizations} onClose={onClose} onSaved={onSaved} /> : <RoleAssignDialog user={query.data} onClose={onClose} onSaved={onSaved} />
}

/** Manage account profiles and employee assignments while binding existing accounts on add. */
export function UserDirectory({ memberType, informationOnly = false, canManageAccount = false, canResetPassword = false }: { memberType: MembershipMemberType; informationOnly?: boolean; canManageAccount?: boolean; canResetPassword?: boolean }) {
  const namespace = useAuthStore(state => state.contextKey)
  const queryClient = useQueryClient()
  const operation = useAccountOperationRecovery(namespace, pending => {
    invalidate()
    setDialogOpen(false)
    setDeleting(null)
    setBatchConfirm(null)
    setSelected(new Set())
    if (pending.action === "RESET_PASSWORD") {
      if (resetting?.id === pending.targetUserId && newPassword) setResetConfirmed(true)
      toast.success("原密码重置操作已确认完成；密码仅在发起窗口的本次操作中展示")
    } else if (pending.action === "BATCH_STATUS") toast.success("原操作已确认；请核对列表，其余账号未自动重新提交")
    else toast.success("原账号操作已确认完成")
  })
  const [page, setPage] = React.useState(1)
  const [size, setSize] = React.useState(10)
  // 关键字与 URL ?q= 双向同步(命令面板实体跳转预填)
  const [keyword, setKeyword] = useSyncedKeyword()
  const [orgFilter, setOrgFilter] = React.useState<string | null>(null)
  const debounced = useDebounced(keyword, 300)

  const tenantsQuery = useQuery({
    queryKey: ["tenants", "options", namespace],
    queryFn: async () => asPage<TenantRecord>(await tenantsApi.options()).records,
    enabled: !!namespace,
    staleTime: 60_000,
    retry: 1,
  })
  const tenants = React.useMemo(() => tenantsQuery.data ?? [], [tenantsQuery.data])

  const orgTreesQueries = useQueries({
    queries: tenants.map((t) => ({
      queryKey: ["org-tree", namespace, t.id],
      queryFn: async () => asArray<OrgNode>(await organizationsApi.tree(t.id)),
      enabled: !!namespace,
      staleTime: 60_000,
      retry: 1,
    })),
  })
  const allOrgTree = React.useMemo(() => {
    const roots: { id: string; name: string; code?: string; children?: OrgNode[] }[] = []
    orgTreesQueries.forEach((q, i) => {
      if (q.data) {
        for (const org of q.data) roots.push({ ...org, name: `${tenants[i]?.name ?? ""} / ${org.name}` })
      }
    })
    return roots
  }, [orgTreesQueries, tenants])

  const listQuery = useQuery({
    queryKey: ["users", namespace, memberType, page, size, debounced, orgFilter],
    queryFn: async () =>
      asPage<UserRecord>(
        await usersApi.list({
          page,
          size,
          keyword: debounced,
          organizationId: orgFilter ?? undefined,
          memberType,
        })
      ),
    enabled: !!namespace,
    staleTime: 30_000,
    retry: 1,
    placeholderData: (prev) => prev,
  })
  React.useEffect(() => {
    setPage(1)
  }, [debounced, orgFilter, size])
  usePageRecovery(page, size, listQuery, setPage)

  const invalidate = () => {
    for (const name of ["users", "user-detail", "memberships", "membership-account-candidates", "profile"]) void queryClient.invalidateQueries({ queryKey: [name] })
  }

  /* ---- 新建 / 编辑 ---- */
  const [dialogOpen, setDialogOpen] = React.useState(false)
  const [editing, setEditing] = React.useState<UserRecord | null>(null)
  const form = useForm<UserForm>({
    resolver: zResolver(userSchema),
    defaultValues: { username: "", password: "", realName: "", email: "", phone: "", gender: "UNKNOWN" },
  })

  const openEdit = (u: UserRecord) => {
    if (!canManageAccount || operation.blocked) return
    setEditing(u)
    form.reset({
      username: u.username,
      password: "____________",
      realName: u.realName ?? "",
      email: u.email ?? "",
      phone: u.phone ?? "",
      gender: (u.gender as "MALE" | "FEMALE" | "UNKNOWN") ?? "UNKNOWN",
    })
    setDialogOpen(true)
  }

  const saveMutation = useMutation({
    mutationFn: async (v: UserForm) => {
      if (!canManageAccount || !editing) throw new Error("没有全局账号资料维护权限")
      await operation.run("UPDATE_PROFILE", editing.id, () => usersApi.update(editing.id, {
          realName: v.realName,
          email: v.email ?? "",
          phone: v.phone ?? "",
          gender: v.gender,
        }))
    },
    onSuccess: () => {
      toast.success(editing ? "用户已更新" : "用户创建成功")
      setDialogOpen(false)
      invalidate()
    },
    onError: (e: Error) => toast.error(e.message || "保存失败"),
  })

  /* ---- 删除 / 状态 ---- */
  const [deleting, setDeleting] = React.useState<UserRecord | null>(null)
  const deleteMutation = useMutation({
    mutationFn: (id: string) => { if (!canManageAccount) throw new Error("没有全局账号退役权限"); return operation.run("RETIRE", id, () => usersApi.remove(id)) },
    onSuccess: () => {
      toast.success("用户已删除")
      setDeleting(null)
      invalidate()
    },
    onError: (e: Error) => { setDeleting(null); toast.error(e.message || "账号退役未完成") },
  })
  const statusMutation = useMutation({
    mutationFn: ({ id, next }: { id: string; next: string }) => { if (!canManageAccount) throw new Error("没有全局账号启停权限"); return operation.run("SET_STATUS", id, () => usersApi.setStatus(id, next)) },
    onSuccess: () => {
      toast.success("状态已更新")
      invalidate()
    },
    onError: (e: Error) => toast.error(e.message || "状态更新失败"),
  })

  /* ---- 批量启用/禁用 ---- */
  const currentUserId = useAuthStore((s) => s.profile?.user.id)
  /** 当前页选中的用户 id(翻页/切筛选/搜索自动清空, 避免跨页误操作) */
  const [selected, setSelected] = React.useState<Set<string>>(new Set())
  /** 待确认的批量动作(ConfirmDialog 打开态) */
  const [batchConfirm, setBatchConfirm] = React.useState<"ENABLED" | "DISABLED" | null>(null)
  const batchStatusMutation = useMutation({
    mutationFn: ({ ids, status }: { ids: string[]; status: "ENABLED" | "DISABLED" }) => {
      if (!canManageAccount) throw new Error("没有全局账号启停权限")
      return operation.run("BATCH_STATUS", null, () => usersApi.batchStatus(ids, status))
    },
    onSuccess: (d) => {
      // 成功 N、失败 M、跳过 K —— 任一非零都在 toast 体现
      const parts = [`成功 ${d.succeeded.length}`]
      if (d.failed.length > 0) parts.push(`失败 ${d.failed.length}`)
      if (d.skipped.length > 0) parts.push(`跳过 ${d.skipped.length}`)
      if (d.failed.length > 0 || d.skipped.length > 0) toast.warning(parts.join("，"))
      else toast.success(parts.join("，"))
      setSelected(new Set())
      setBatchConfirm(null)
      invalidate()
    },
    onError: (e) => { setBatchConfirm(null); toast.error(e instanceof Error ? e.message : "批量操作未完成") },
  })

  /* ---- 重置密码 ---- */
  const [resetting, setResetting] = React.useState<UserRecord | null>(null)
  const [newPassword, setNewPassword] = React.useState<string | null>(null)
  const [resetConfirmed, setResetConfirmed] = React.useState(false)
  const resetMutation = useMutation({
    mutationFn: ({ id, pwd }: { id: string; pwd: string }) => { if (!canResetPassword) throw new Error("没有全局账号密码重置权限"); return operation.run("RESET_PASSWORD", id, () => usersApi.resetPassword(id, pwd)) },
    onSuccess: () => {
      toast.success("密码已重置,请将新密码告知用户")
      setResetConfirmed(true)
    },
    onError: (e: Error) => {
      toast.error(e.message || "重置失败")
      setResetConfirmed(false)
    },
  })
  const openReset = (u: UserRecord) => {
    if (operation.blocked || !canResetPassword || u.id === currentUserId) return
    const pwd = generatePassword()
    setResetting(u)
    setNewPassword(pwd)
    setResetConfirmed(false)
    resetMutation.mutate({ id: u.id, pwd })
  }

  /* ---- 详情抽屉 ---- */
  const [detailUser, setDetailUser] = React.useState<UserRecord | null>(null)

  /* ---- 表格密度 ---- */
  const { density } = useTableDensity()

  const records = React.useMemo(() => listQuery.data?.records ?? [], [listQuery.data])
  const total = listQuery.data?.total ?? 0

  /* 翻页 / 切筛选 / 搜索时清空选择(对齐通知中心语义) */
  React.useEffect(() => {
    setSelected(new Set())
  }, [page, debounced, orgFilter, size])
  /* 记录集变化时把选择裁剪到当前页(被删除等已不存在的行自动移出选择) */
  React.useEffect(() => {
    setSelected((prev) => {
      if (prev.size === 0) return prev
      const ids = new Set(records.map((u) => u.id))
      const next = new Set([...prev].filter((id) => ids.has(id)))
      return next.size === prev.size ? prev : next
    })
  }, [records])

  /* 可选行 = 当前页排除当前登录用户自身(不能禁用当前登录用户, 服务端同步兜底) */
  const selectableIds = records.filter((u) => u.id !== currentUserId).map((u) => u.id)
  const selectedOnPage = selectableIds.filter((id) => selected.has(id))
  const allSelected = selectableIds.length > 0 && selectedOnPage.length === selectableIds.length
  const someSelected = selectedOnPage.length > 0 && !allSelected
  const toggleOne = (id: string) =>
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  const selectAllOnPage = () => setSelected(new Set(selectableIds))
  const clearSelection = () => setSelected(new Set())

  /* ---- 列显隐 ---- */
  const { visibleSet: userCols, isVisible: columnVisible, setVisible } = useColumnVisibility(`users:${memberType}`, USER_COLUMNS)
  const isVisible = (key: string) => columnVisible(key) && (memberType === "EMPLOYEE" || key !== "roles")
  return (
    <div>
      <PageHeader
        title="账号安全管理"
        description="这里的资料修改、账号启停、退役和密码重置会影响该账号的全部员工与客户身份。"
        icon={<Shield className="size-5" />}
      />

      {(operation.state.phase === "unknown" || operation.state.phase === "recovering" || operation.state.phase === "failed") && <div role="alert" className="mb-4 space-y-3 rounded-xl border border-amber-500/30 bg-amber-500/5 p-4"><p className="text-sm font-medium">{operation.state.phase === "failed" ? "账号操作未执行完成" : "账号操作结果待确认"}</p><p className="break-words text-sm text-muted-foreground">{operation.state.message}</p>{operation.state.phase !== "failed" && <><p className="text-xs text-muted-foreground">确认原操作前，账号写入已暂停。{!operation.state.operationId && "未收到操作编号，请联系平台管理员核对服务端账号操作记录；重新读取列表不会解除暂缓。"}</p><div className="flex flex-wrap gap-2">{operation.state.operationId && <Button variant="outline" size="sm" disabled={operation.state.phase === "recovering"} onClick={() => void operation.recover().catch(() => undefined)}>{operation.state.phase === "recovering" && <Loader2 className="size-4 animate-spin" />}查询并恢复原操作</Button>}<Button variant="ghost" size="sm" onClick={() => void listQuery.refetch()}>重新读取账号状态</Button></div></>}</div>}

      {/* 工具栏 */}
      <div className="mb-4 flex flex-col gap-2 sm:flex-row sm:items-center">
        <div className="relative flex-1 sm:max-w-xs">
          <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={keyword}
            onChange={(e) => setKeyword(e.target.value)}
            placeholder="搜索用户名 / 姓名 / 邮箱"
            aria-label="搜索用户"
            className="pl-9"
          />
        </div>
        <EntityTreePicker
          nodes={allOrgTree}
          value={orgFilter}
          onSelect={setOrgFilter}
          placeholder="按组织筛选"
          className="w-full sm:w-56"
          icon={<Shield className="size-4 shrink-0 text-muted-foreground" />}
        />
        <div className="flex items-center gap-2 sm:ml-auto">
          <span className="text-xs text-muted-foreground">
            {listQuery.isFetching && <Loader2 className="mr-1 inline size-3 animate-spin" />}
            共 {total} 位用户
          </span>
          <ColumnVisibilityDropdown
            table={`users:${memberType}`}
            columns={USER_COLUMNS.filter(column => memberType === "EMPLOYEE" || column.key !== "roles")}
            visible={[...userCols]}
            onChange={setVisible}
          />
          <TableDensityToggle />
        </div>
      </div>

      {/* 批量操作栏:选中 > 0 时浮现, sticky 于表格上方(样式与通知中心批量栏同款) */}
      {!informationOnly && canManageAccount && selected.size > 0 && (
        <div
          role="toolbar"
          aria-label="批量操作"
          className="sticky top-0 z-20 mb-3 flex flex-wrap items-center gap-2 rounded-xl border bg-muted/70 px-3 py-2 shadow-sm backdrop-blur animate-in fade-in slide-in-from-top-2 duration-200"
        >
          <span className="inline-flex items-center gap-2 text-sm font-medium">
            <span className="flex size-5 items-center justify-center rounded-md bg-primary text-primary-foreground">
              <Check className="size-3" />
            </span>
            已选 <span className="tabular-nums">{selected.size}</span> 项
          </span>
          <span className="h-5 w-px bg-border" aria-hidden />
          <Button
            variant="outline"
            size="sm"
            onClick={() => setBatchConfirm("ENABLED")}
            disabled={batchStatusMutation.isPending || operation.blocked}
          >
            {batchStatusMutation.isPending && batchStatusMutation.variables?.status === "ENABLED" ? (
              <Loader2 className="size-4 animate-spin" />
            ) : (
              <UserCheck className="size-4" />
            )}
            批量启用
          </Button>
          <Button
            variant="destructive"
            size="sm"
            onClick={() => setBatchConfirm("DISABLED")}
            disabled={batchStatusMutation.isPending || operation.blocked}
          >
            {batchStatusMutation.isPending && batchStatusMutation.variables?.status === "DISABLED" ? (
              <Loader2 className="size-4 animate-spin" />
            ) : (
              <UserX className="size-4" />
            )}
            批量禁用
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="ml-auto size-11 text-muted-foreground hover:text-foreground"
            onClick={clearSelection}
            aria-label="清空选择"
            title="清空选择"
          >
            <X className="size-4" />
          </Button>
        </div>
      )}

      {/* 表格 */}
      <div className="rounded-xl border bg-card">
        {listQuery.isLoading ? (
          <div className="p-2">
            <TableSkeleton cols={9} />
          </div>
        ) : listQuery.isError ? (
          <ErrorState
            className="m-2 border-0 bg-transparent"
            message={listQuery.error instanceof Error ? listQuery.error.message : undefined}
            onRetry={() => listQuery.refetch()}
          />
        ) : records.length === 0 ? (
          <EmptyState
            title={keyword || orgFilter ? "没有匹配的用户" : "还没有用户"}
            description={keyword || orgFilter ? "调整筛选条件试试" : "新建成员并填写账号信息后，将在这里显示"}
          />
        ) : (
          <Table>
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                {!informationOnly && canManageAccount && <TableHead className="w-10 pl-5">
                  <Checkbox
                    checked={allSelected ? true : someSelected ? "indeterminate" : false}
                    onCheckedChange={() => (allSelected ? clearSelection() : selectAllOnPage())}
                    aria-label="全选本页"
                  />
                </TableHead>}
                <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">用户</TableHead>
                <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">姓名</TableHead>
                {isVisible("contact") && (
                  <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">联系方式</TableHead>
                )}
                {isVisible("status") && (
                  <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">状态</TableHead>
                )}
                {isVisible("org") && (
                  <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">所属组织</TableHead>
                )}
                {isVisible("roles") && (
                  <TableHead className="text-right text-xs font-medium uppercase tracking-wider text-muted-foreground">角色</TableHead>
                )}
                {isVisible("lastLogin") && (
                  <TableHead className="text-xs font-medium uppercase tracking-wider text-muted-foreground">最后登录</TableHead>
                )}
                <TableHead className="pr-5 text-right text-xs font-medium uppercase tracking-wider text-muted-foreground">操作</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody className={DENSITY_BODY_CLASS[density]}>
              {records.map((u) => (
                <TableRow key={u.id} data-state={selected.has(u.id) ? "selected" : undefined}>
                  {!informationOnly && canManageAccount && <TableCell className="pl-5">
                    {u.id === currentUserId ? (
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <span tabIndex={-1} className="inline-flex">
                            <Checkbox disabled aria-label="不能禁用当前登录用户" />
                          </span>
                        </TooltipTrigger>
                        <TooltipContent>不能禁用当前登录用户</TooltipContent>
                      </Tooltip>
                    ) : (
                      <Checkbox
                        checked={selected.has(u.id)}
                        onCheckedChange={() => toggleOne(u.id)}
                        aria-label={`选择用户 ${u.realName || u.username}`}
                      />
                    )}
                  </TableCell>}
                  <TableCell>
                    <div className="flex items-center gap-2.5">
                      <Avatar className="size-8 border">
                        <AvatarFallback className="bg-primary/10 text-xs font-semibold text-primary">
                          {(u.realName || u.username).slice(0, 1).toUpperCase()}
                        </AvatarFallback>
                      </Avatar>
                      <div className="min-w-0">
                        <button
                          type="button"
                          className="truncate text-left text-sm font-medium hover:text-primary hover:underline"
                          onClick={() => setDetailUser(u)}
                          title="查看用户详情"
                        >
                          {u.realName || u.username}
                        </button>
                        <p className="truncate font-mono text-xs text-muted-foreground">@{u.username}</p>
                      </div>
                    </div>
                  </TableCell>
                  <TableCell>{u.realName || "—"}</TableCell>
                  {isVisible("contact") && (
                    <TableCell>
                      <div className="max-w-[13rem] space-y-0.5 text-xs">
                        <p className="truncate text-muted-foreground" title={u.email || undefined}>
                          {u.email || "—"}
                        </p>
                        <p className="truncate text-muted-foreground" title={u.phone || undefined}>
                          {u.phone || "—"}
                        </p>
                      </div>
                    </TableCell>
                  )}
                  {isVisible("status") && (
                    <TableCell>
                      <div className="flex items-center gap-2">
                        <StatusBadge status={u.status} />
                        {!informationOnly && canManageAccount && <Switch
                          checked={u.status === "ENABLED"}
                          onCheckedChange={(v) => statusMutation.mutate({ id: u.id, next: v ? "ENABLED" : "DISABLED" })}
                          aria-label={`切换全局账号 ${u.username} 状态`}
                          disabled={statusMutation.isPending || operation.blocked || u.id === currentUserId}
                        />}
                      </div>
                    </TableCell>
                  )}
                  {isVisible("org") && (
                    <TableCell>
                      <div className="flex max-w-[16rem] flex-wrap items-center gap-1">
                        {u.memberships.length === 0 && <span className="text-xs text-muted-foreground">—</span>}
                        {u.memberships.slice(0, 2).map((m, i) => (
                          <Badge key={`${m.organizationId}-${i}`} variant="secondary" className="max-w-[8rem] truncate text-[11px] font-normal">
                            {m.organizationName}
                          </Badge>
                        ))}
                        {u.memberships.length > 2 && (
                          <Tooltip>
                            <TooltipTrigger asChild>
                              <Badge variant="outline" className="cursor-default text-[11px]">
                                +{u.memberships.length - 2}
                              </Badge>
                            </TooltipTrigger>
                            <TooltipContent className="max-w-56">
                              <p className="mb-1 text-xs font-medium">全部组织</p>
                              {u.memberships.slice(2).map((m, i) => (
                                <p key={i} className="text-xs">
                                  {m.organizationName}
                                  {m.departmentName ? ` · ${m.departmentName}` : ""}
                                </p>
                              ))}
                            </TooltipContent>
                          </Tooltip>
                        )}
                      </div>
                    </TableCell>
                  )}
                  {isVisible("roles") && (
                    <TableCell className="text-right tabular-nums">{u.roleCount}</TableCell>
                  )}
                  {isVisible("lastLogin") && (
                    <TableCell className="text-xs text-muted-foreground" title={formatDateTime(u.lastLoginAt)}>
                      {u.lastLoginAt ? formatRelative(u.lastLoginAt) : "从未登录"}
                    </TableCell>
                  )}
                  <TableCell className="pr-5">
                    <div className="flex items-center justify-end gap-0.5">
                      {informationOnly ? <Button variant="ghost" size="sm" onClick={() => setDetailUser(u)}><Eye className="size-4" />详情</Button> : <>
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            variant="ghost"
                            size="icon"
                            className="size-8"
                            aria-label="用户详情"
                            onClick={() => setDetailUser(u)}
                          >
                            <Eye className="size-4" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>详情</TooltipContent>
                      </Tooltip>
                      {canResetPassword && <Tooltip>
                        <TooltipTrigger asChild>
                          <Button variant="ghost" size="icon" className="size-8" aria-label="重置账号密码" disabled={operation.blocked || u.id === currentUserId} onClick={() => openReset(u)}>
                            <KeyRound className="size-4" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>{u.id === currentUserId ? "修改本人密码请使用个人中心" : "重置账号密码（影响所有身份）"}</TooltipContent>
                      </Tooltip>}
                      {canManageAccount && <Tooltip>
                        <TooltipTrigger asChild>
                          <Button variant="ghost" size="icon" className="size-8" aria-label="编辑账号" disabled={operation.blocked} onClick={() => openEdit(u)}>
                            <Pencil className="size-4" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>编辑</TooltipContent>
                      </Tooltip>}
                      {canManageAccount && <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            variant="ghost"
                            size="icon"
                            className="size-8 text-destructive hover:text-destructive"
                            aria-label="退役账号"
                            disabled={operation.blocked || u.id === currentUserId}
                            onClick={() => setDeleting(u)}
                          >
                            <Trash2 className="size-4" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent>退役账号（影响所有身份）</TooltipContent>
                      </Tooltip>}
                      </>}
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
        {!listQuery.isLoading && !listQuery.isError && total > 0 && (
          <div className="border-t px-4 py-3">
            <DataPagination page={page} size={size} total={total} onPageChange={setPage} onSizeChange={setSize} />
          </div>
        )}
      </div>

      {/* 新建/编辑 */}
      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent className="sm:max-w-lg">
          <DialogHeader>
            <DialogTitle>{editing ? `编辑用户「${editing.realName || editing.username}」` : "新建用户"}</DialogTitle>
            <DialogDescription>{editing ? "用户名创建后不可修改" : "创建后默认不属于任何组织,可在列表中配置成员关系"}</DialogDescription>
          </DialogHeader>
          <Form {...form}>
            <form id="user-form" onSubmit={form.handleSubmit((v) => saveMutation.mutate(v))} className="space-y-4">
              <div className="grid gap-4 sm:grid-cols-2">
                <FormField
                  control={form.control}
                  name="username"
                  render={({ field }) => (
                    <FormItem>
                      <FormLabel>
                        用户名 <span className="text-destructive">*</span>
                      </FormLabel>
                      <FormControl>
                        <Input placeholder="如 zhangsan" className="font-mono" {...field} disabled={!!editing} />
                      </FormControl>
                      <FormMessage />
                    </FormItem>
                  )}
                />
                <FormField
                  control={form.control}
                  name="realName"
                  render={({ field }) => (
                    <FormItem>
                      <FormLabel>
                        姓名 <span className="text-destructive">*</span>
                      </FormLabel>
                      <FormControl>
                        <Input placeholder="如 张三" {...field} />
                      </FormControl>
                      <FormMessage />
                    </FormItem>
                  )}
                />
              </div>

              {!editing && (
                <FormField
                  control={form.control}
                  name="password"
                  render={({ field }) => (
                    <FormItem>
                      <FormLabel>
                        初始密码 <span className="text-destructive">*</span>
                      </FormLabel>
                      <div className="flex gap-2">
                        <FormControl>
                          <Input className="font-mono" {...field} autoComplete="new-password" />
                        </FormControl>
                        <Button
                          type="button"
                          variant="outline"
                          size="icon"
                          aria-label="生成强密码"
                          title="生成强密码"
                          onClick={() => form.setValue("password", generatePassword(), { shouldValidate: true })}
                        >
                          <RefreshCw className="size-4" />
                        </Button>
                        <CopyButton text={field.value} size="icon" />
                      </div>
                      <FormDescription>已自动生成强密码,可复制后告知用户</FormDescription>
                      <FormMessage />
                    </FormItem>
                  )}
                />
              )}

              <div className="grid gap-4 sm:grid-cols-2">
                <FormField
                  control={form.control}
                  name="email"
                  render={({ field }) => (
                    <FormItem>
                      <FormLabel>邮箱</FormLabel>
                      <FormControl>
                        <Input type="email" placeholder="选填" {...field} />
                      </FormControl>
                      <FormMessage />
                    </FormItem>
                  )}
                />
                <FormField
                  control={form.control}
                  name="phone"
                  render={({ field }) => (
                    <FormItem>
                      <FormLabel>电话</FormLabel>
                      <FormControl>
                        <Input placeholder="选填" {...field} />
                      </FormControl>
                      <FormMessage />
                    </FormItem>
                  )}
                />
              </div>

              <FormField
                control={form.control}
                name="gender"
                render={({ field }) => (
                  <FormItem>
                    <FormLabel>性别</FormLabel>
                    <Select onValueChange={field.onChange} value={field.value}>
                      <FormControl>
                        <SelectTrigger className="w-full sm:w-40">
                          <SelectValue />
                        </SelectTrigger>
                      </FormControl>
                      <SelectContent>
                        <SelectItem value="MALE">男</SelectItem>
                        <SelectItem value="FEMALE">女</SelectItem>
                        <SelectItem value="UNKNOWN">未知</SelectItem>
                      </SelectContent>
                    </Select>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </form>
          </Form>
          <DialogFooter>
            <Button variant="outline" onClick={() => setDialogOpen(false)} disabled={saveMutation.isPending}>
              取消
            </Button>
            <Button type="submit" form="user-form" disabled={saveMutation.isPending || operation.blocked || !canManageAccount}>
              {saveMutation.isPending && <Loader2 className="size-4 animate-spin" />}
              {editing ? "保存更改" : "创建"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* 重置密码结果 */}
      <Dialog open={!!resetting} onOpenChange={(o) => !o && (setResetting(null), setNewPassword(null))}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>重置密码</DialogTitle>
            <DialogDescription>
              {resetting ? `重置「${resetting.realName || resetting.username}」的全局登录密码` : ""}
            </DialogDescription>
          </DialogHeader>
          {resetMutation.isPending || operation.state.phase === "recovering" ? (
            <div className="flex items-center justify-center gap-2 py-8 text-sm text-muted-foreground">
              <Loader2 className="size-4 animate-spin" />
              正在重置...
            </div>
          ) : resetConfirmed && newPassword ? (
            <div className="space-y-3">
              <div className="rounded-lg border bg-muted/50 p-3">
                <code className="block break-all font-mono text-lg tracking-wider">{newPassword}</code>
              </div>
              <div className="flex items-center justify-between">
                <CopyButton text={newPassword} label="复制新密码" />
                <Button variant="outline" size="sm" disabled={operation.blocked} onClick={() => openReset(resetting!)}>
                  <RefreshCw className="size-3.5" />
                  重新生成
                </Button>
              </div>
              <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
                <Copy className="mt-0.5 size-3 shrink-0" />
                请立即复制并妥善转达给用户,关闭后不再展示。
              </p>
            </div>
          ) : <div role="alert" className="space-y-3 rounded-lg border border-amber-500/30 bg-amber-500/5 p-4"><p className="text-sm font-medium">{operation.state.phase === "unknown" ? "重置结果待确认" : "密码重置未完成"}</p><p className="break-words text-sm text-muted-foreground">{operation.state.message || resetMutation.error?.message || "请重新核验账号后重试"}</p>{operation.state.phase === "unknown" ? operation.state.operationId ? <Button variant="outline" size="sm" onClick={() => void operation.recover().catch(() => undefined)}>查询并恢复原操作</Button> : <p className="text-xs text-muted-foreground">未收到操作编号，请联系平台管理员核对原操作。确认前不会再次重置。</p> : <Button variant="outline" size="sm" disabled={!canResetPassword} onClick={() => resetting && openReset(resetting)}>重新发起重置</Button>}</div>}
          <DialogFooter>
            <Button disabled={resetMutation.isPending || operation.state.phase === "recovering"} onClick={() => (setResetting(null), setNewPassword(null), setResetConfirmed(false))}>{resetConfirmed ? "完成" : "关闭"}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={!!detailUser} onOpenChange={open => !open && setDetailUser(null)}>
        <DialogContent>
          <DialogHeader><DialogTitle>用户信息 · {detailUser?.realName || detailUser?.username}</DialogTitle><DialogDescription>查看{memberType === "EMPLOYEE" ? "员工" : "客户"}的账号资料与所属组织。</DialogDescription></DialogHeader>
          <div className="space-y-3 text-sm"><p>姓名：{detailUser?.realName || "—"}</p><p>用户名：{detailUser?.username}</p><p>邮箱：{detailUser?.email || "—"}</p><p>电话：{detailUser?.phone || "—"}</p><p>所属组织：{detailUser?.memberships.map(member => member.organizationName).join("、") || "—"}</p><p>账号状态：{detailUser?.status === "ENABLED" ? "已启用" : "已禁用"}</p></div>
          <DialogFooter><Button variant="outline" onClick={() => setDetailUser(null)}>关闭</Button>{!informationOnly && canManageAccount && <Button disabled={operation.blocked} onClick={() => { const user = detailUser; setDetailUser(null); if (user) openEdit(user) }}>编辑账号</Button>}</DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={!!deleting}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`退役账号「${(deleting?.realName || deleting?.username) ?? ""}」?`}
        description="将退役全局账号，并处理其全部员工、客户成员关系与角色分配。"
        loading={deleteMutation.isPending}
        onConfirm={() => deleting && !operation.blocked && deleteMutation.mutate(deleting.id)}
      />


      {/* 批量启用/禁用二次确认(文案随动作切换, 禁用强调不可登录但可随时重新启用) */}
      <ConfirmDialog
        open={!!batchConfirm}
        onOpenChange={(o) => !o && setBatchConfirm(null)}
        title={
          batchConfirm === "DISABLED"
            ? `批量禁用选中的 ${selected.size} 个用户?`
            : `批量启用选中的 ${selected.size} 个用户?`
        }
        description={
          batchConfirm === "DISABLED" ? (
            <>
              将禁用当前选中的 <b className="tabular-nums">{selected.size}</b>{" "}
              个用户,禁用后这些用户将无法登录,可随时重新启用。
            </>
          ) : (
            <>
              将启用当前选中的 <b className="tabular-nums">{selected.size}</b>{" "}
              个用户,启用后即可正常登录。
            </>
          )
        }
        confirmText={batchConfirm === "DISABLED" ? "批量禁用" : "批量启用"}
        loading={batchStatusMutation.isPending}
        onConfirm={() =>
          batchConfirm && !operation.blocked && batchStatusMutation.mutate({ ids: [...selected], status: batchConfirm })
        }
      />
    </div>
  )
}

/* ============ 成员关系弹窗 ============ */

interface MembershipRow {
  organizationId: string
  departmentId: string | null
  position: string
}

function MembershipDialog({
  user,
  onClose,
  allOrgTree,
  onSaved,
}: {
  user: UserRecord | null
  onClose: () => void
  allOrgTree: PickerNode[]
  onSaved: () => void
}) {
  const queryClient = useQueryClient()
  const namespace = useAuthStore(state => state.contextKey)
  const [rows, setRows] = React.useState<MembershipRow[]>([])
  const [saving, setSaving] = React.useState(false)
  const [initialized, setInitialized] = React.useState(false)

  const query = useQuery({
    queryKey: ["user-memberships", namespace, user?.id],
    queryFn: async () => {
      const rows = asArray<{ organizationId: string; tenantId: string; departmentId: string | null; position: string; memberType: string }>(await usersApi.memberships(user!.id))
      if (rows.some(row => row.memberType !== "EMPLOYEE")) throw new Error("员工批量关系响应包含未确认的身份，请重新读取")
      const allowed = new Set(flattenPicker(allOrgTree).map(organization => organization.id))
      if (rows.some(row => !allowed.has(row.organizationId))) throw new Error("员工组织范围已变化，请刷新列表后重试")
      return rows
    },
    enabled: !!namespace && !!user,
    retry: 1,
  })

  React.useEffect(() => {
    if (!initialized && query.isSuccess && !query.isFetching && query.data) {
      setRows(query.data.map((m) => ({ organizationId: m.organizationId, departmentId: m.departmentId, position: m.position ?? "" })))
      setInitialized(true)
    }
  }, [initialized, query.isSuccess, query.isFetching, query.data])

  const updateRow = (i: number, patch: Partial<MembershipRow>) => {
    setRows((rs) => rs.map((r, idx) => (idx === i ? { ...r, ...patch } : r)))
  }

  const save = async () => {
    if (!user || !initialized || !query.isSuccess || saving) return
    const invalid = rows.find((r) => !r.organizationId)
    if (invalid !== undefined && rows.some((r) => !r.organizationId)) {
      toast.error("存在未选择组织的行,请补全或删除")
      return
    }
    setSaving(true)
    try {
      await usersApi.saveMemberships(
        user.id,
        rows.map((r) => ({ organizationId: r.organizationId, departmentId: r.departmentId || null, position: r.position }))
      )
      toast.success("成员关系已保存")
      onSaved()
      queryClient.invalidateQueries({ queryKey: ["user-memberships", namespace, user.id] })
      queryClient.invalidateQueries({ queryKey: ["profile"] })
      queryClient.invalidateQueries({ queryKey: ["permissions"] })
      queryClient.invalidateQueries({ queryKey: ["auth-menus"] })
      onClose()
    } catch (e) {
      toast.error(e instanceof Error ? e.message : "保存失败")
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open={!!user} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>员工成员关系 · {user?.realName || user?.username}</DialogTitle>
          <DialogDescription>仅替换管理范围内的员工组织、部门与岗位。客户和范围外关系保留，已停用员工不会被自动启用；独立启停请使用成员视图。</DialogDescription>
        </DialogHeader>

        {query.isLoading || !initialized && query.isFetching ? (
          <div className="space-y-2">
            {Array.from({ length: 3 }).map((_, i) => (
              <div key={i} className="h-16 animate-pulse rounded-lg bg-muted" />
            ))}
          </div>
        ) : query.isError ? (
          <ErrorState
            message={query.error instanceof Error ? query.error.message : undefined}
            onRetry={() => query.refetch()}
          />
        ) : (
          <ScrollArea className="max-h-[55vh] pr-3">
            <div className="space-y-2">
              {rows.length === 0 && (
                <EmptyState className="py-8" title="暂无成员关系" description="点击下方按钮添加第一行" />
              )}
              {rows.map((r, i) => (
                <MembershipRowEditor
                  key={i}
                  index={i}
                  row={r}
                  allOrgTree={allOrgTree}
                  onChange={(p) => updateRow(i, p)}
                  onRemove={() => setRows((rs) => rs.filter((_, idx) => idx !== i))}
                />
              ))}
              <Button variant="outline" size="sm" className="w-full" onClick={() => setRows((rs) => [...rs, { organizationId: "", departmentId: null, position: "" }])}>
                <Plus className="size-4" />
                添加成员关系
              </Button>
            </div>
          </ScrollArea>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={saving}>
            取消
          </Button>
          <Button onClick={save} disabled={saving || !initialized || !query.isSuccess}>
            {saving && <Loader2 className="size-4 animate-spin" />}
            保存成员关系
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function MembershipRowEditor({
  row,
  allOrgTree,
  onChange,
  onRemove,
}: {
  index: number
  row: MembershipRow
  allOrgTree: PickerNode[]
  onChange: (patch: Partial<MembershipRow>) => void
  onRemove: () => void
}) {
  const namespace = useAuthStore(state => state.contextKey)
  const deptQuery = useQuery({
    queryKey: ["dept-tree", "member-assignment", namespace, row.organizationId],
    queryFn: async ({ signal }) => asArray<DeptNode>(await departmentsApi.tree(row.organizationId, signal, "member-assignment")),
    enabled: !!namespace && !!row.organizationId,
    staleTime: 30_000,
    retry: 1,
  })

  return (
    <div className="flex flex-col gap-2 rounded-lg border p-3 sm:flex-row sm:items-start">
      <div className="grid flex-1 gap-2 sm:grid-cols-2">
        <EntityTreePicker
          nodes={allOrgTree as never}
          value={row.organizationId || null}
          onSelect={(id) => onChange({ organizationId: id ?? "", departmentId: null, position: "" })}
          placeholder="选择组织"
          allowClear={false}
          icon={<Shield className="size-4 shrink-0 text-muted-foreground" />}
        />
        <EntityTreePicker
          nodes={deptQuery.data ?? []}
          value={row.departmentId}
          onSelect={(id) => onChange({ departmentId: id })}
          placeholder={row.organizationId ? "选择部门(可空)" : "请先选组织"}
          disabled={!row.organizationId || !deptQuery.isSuccess}
          icon={<Users className="size-4 shrink-0 text-muted-foreground" />}
        />
        {deptQuery.isError && <p role="alert" className="text-xs text-destructive sm:col-span-2">部门加载失败，请重新读取当前组织。</p>}
        <div className="sm:col-span-2"><PositionSelect organizationId={row.organizationId} value={row.position} onChange={position => onChange({ position })} /></div>
      </div>
      <Button variant="ghost" size="icon" className="size-8 shrink-0 text-destructive hover:text-destructive" aria-label="删除此行" onClick={onRemove}>
        <Trash2 className="size-4" />
      </Button>
    </div>
  )
}

/* ============ 分配角色弹窗 ============ */

function RoleAssignDialog({
  user,
  onClose,
  onSaved,
}: {
  user: UserRecord | null
  onClose: () => void
  onSaved: () => void
}) {
  const queryClient = useQueryClient()
  const [checked, setChecked] = React.useState<Set<string>>(new Set())
  const [saving, setSaving] = React.useState(false)
  const [initialized, setInitialized] = React.useState(false)

  const userRolesQuery = useQuery({
    queryKey: ["user-roles", user?.id],
    queryFn: async () =>
      asArray<{ roleId: string; organizationId: string }>(await usersApi.roles(user!.id)),
    enabled: !!user,
    retry: 1,
  })

  const orgIds = React.useMemo(() => {
    const ids = new Set<string>()
    for (const m of user ? employeeMemberships(user, true) : []) ids.add(m.organizationId)
    return [...ids]
  }, [user])

  const rolesQueries = useQueries({
    queries: orgIds.map((orgId) => ({
      queryKey: ["roles", "by-org", orgId],
      queryFn: async () => {
        const records: RoleRecord[] = []
        for (let page = 1; ; page++) {
          const result = asPage<RoleRecord>(await rolesApi.list({ organizationId: orgId, page, size: 200 }))
          records.push(...result.records)
          if (result.records.length === 0 || records.length >= result.total) return records
        }
      },
      staleTime: 30_000,
      retry: 1,
      enabled: !!user,
    })),
  })

  React.useEffect(() => {
    if (!initialized && userRolesQuery.isSuccess && !userRolesQuery.isFetching && userRolesQuery.data) {
      setChecked(new Set(userRolesQuery.data.map((r) => r.roleId)))
      setInitialized(true)
    }
  }, [initialized, userRolesQuery.isSuccess, userRolesQuery.isFetching, userRolesQuery.data])

  const ready = initialized && userRolesQuery.isSuccess && rolesQueries.every((query) => query.isSuccess)
  const save = async () => {
    if (!user || !ready || saving) return
    const allRoles = rolesQueries.flatMap((q) => q.data ?? [])
    // Preserve assigned roles outside the visible candidate set, including
    // memberships that were removed while this user's list row was cached.
    const known = new Map((userRolesQuery.data ?? []).map((item) => [item.roleId, item]))
    for (const role of allRoles) known.set(role.id, { roleId: role.id, organizationId: role.organizationId })
    const items = [...known.values()].filter((item) => checked.has(item.roleId))
    setSaving(true)
    try {
      await usersApi.saveRoles(user.id, items)
      toast.success("角色分配已保存")
      onSaved()
      queryClient.invalidateQueries({ queryKey: ["user-roles", user.id] })
      onClose()
    } catch (e) {
      toast.error(e instanceof Error ? e.message : "保存失败")
    } finally {
      setSaving(false)
    }
  }

  const orgName = (orgId: string) => user?.memberships.find((m) => m.organizationId === orgId)?.organizationName ?? orgId.slice(0, 8)

  return (
    <Dialog open={!!user} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>分配角色 · {user?.realName || user?.username}</DialogTitle>
          <DialogDescription>仅在用户所属组织范围内分配;角色可用菜单由该组织授权范围决定</DialogDescription>
        </DialogHeader>

        {userRolesQuery.isLoading || !initialized && userRolesQuery.isFetching ? (
          <div className="space-y-2">
            {Array.from({ length: 3 }).map((_, i) => (
              <div key={i} className="h-10 animate-pulse rounded-lg bg-muted" />
            ))}
          </div>
        ) : userRolesQuery.isError ? (
          <ErrorState
            message={userRolesQuery.error instanceof Error ? userRolesQuery.error.message : undefined}
            onRetry={() => userRolesQuery.refetch()}
          />
        ) : orgIds.length === 0 ? (
          <EmptyState className="py-8" title="该用户暂无组织归属" description="请先在「成员关系」中为其添加组织" />
        ) : (
          <ScrollArea className="max-h-[55vh] pr-3">
            <div className="space-y-4">
              {orgIds.map((orgId, oi) => {
                const roles = rolesQueries[oi]?.data ?? []
                return (
                  <div key={orgId}>
                    <p className="mb-2 flex items-center gap-2 text-xs font-medium uppercase tracking-wide text-muted-foreground">
                      <Shield className="size-3.5" />
                      {orgName(orgId)}
                      <Separator className="flex-1" />
                      <span className="font-normal normal-case">{checked.size > 0 ? `${roles.filter((r) => checked.has(r.id)).length}/${roles.length}` : `${roles.length} 个角色`}</span>
                    </p>
                    {rolesQueries[oi]?.isLoading ? (
                      <div className="space-y-1.5">
                        {Array.from({ length: 2 }).map((_, i) => (
                          <div key={i} className="h-9 animate-pulse rounded-md bg-muted" />
                        ))}
                      </div>
                    ) : rolesQueries[oi]?.isError ? (
                      <ErrorState
                        message={rolesQueries[oi].error?.message}
                        onRetry={() => { void rolesQueries[oi].refetch() }}
                      />
                    ) : roles.length === 0 ? (
                      <p className="rounded-lg border border-dashed p-3 text-center text-xs text-muted-foreground">
                        该组织暂无角色,请先在「角色管理」创建
                      </p>
                    ) : (
                      <div className="space-y-1">
                        {roles.map((r) => (
                          <label
                            key={r.id}
                            className="flex cursor-pointer items-center gap-3 rounded-lg border px-3 py-2 transition-colors hover:bg-muted/50"
                          >
                            <Checkbox
                              checked={checked.has(r.id)}
                              onCheckedChange={(v) =>
                                setChecked((prev) => {
                                  const next = new Set(prev)
                                  if (v) next.add(r.id)
                                  else next.delete(r.id)
                                  return next
                                })
                              }
                              aria-label={`角色 ${r.name}`}
                            />
                            <span className="min-w-0 flex-1">
                              <span className="flex items-center gap-2">
                                <span className="truncate text-sm font-medium">{r.name}</span>
                                {r.builtIn && <Badge variant="outline" className="text-[10px]">内置</Badge>}
                              </span>
                              <span className="block truncate font-mono text-[11px] text-muted-foreground">{r.code}</span>
                            </span>
                            <span className="shrink-0 text-xs text-muted-foreground">{r.menuCount} 菜单</span>
                          </label>
                        ))}
                      </div>
                    )}
                  </div>
                )
              })}
            </div>
          </ScrollArea>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={saving}>
            取消
          </Button>
          <Button onClick={save} disabled={saving || !ready}>
            {saving && <Loader2 className="size-4 animate-spin" />}
            保存角色分配
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
