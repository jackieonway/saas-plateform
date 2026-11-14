import { useQuery } from "@tanstack/react-query"
import { positionsApi } from "@/api/positions"
import { useAuthStore } from "@/stores/auth"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Button } from "@/components/ui/button"

export function PositionSelect({ organizationId, value, onChange, disabled = false }: {
  organizationId: string
  value: string
  onChange: (value: string) => void
  disabled?: boolean
}) {
  const namespace = useAuthStore(state => state.contextKey)
  const query = useQuery({
    queryKey: ["position-options", namespace, organizationId],
    queryFn: ({ signal }) => positionsApi.list(organizationId, signal, "member-assignment"),
    enabled: !!namespace && !!organizationId,
    staleTime: 0,
    retry: 1,
  })
  const options = query.isSuccess ? query.data.filter(option => option.organizationId === organizationId) : []
  const unavailable = !!value && !options.some(option => option.name === value)
  return <div className="space-y-1.5">
    <Select value={value ? options.find(option => option.name === value)?.id ?? "__retained" : "__none"} onValueChange={selected => onChange(selected === "__none" ? "" : options.find(option => option.id === selected)?.name ?? value)} disabled={disabled || !organizationId || !query.isSuccess}>
      <SelectTrigger aria-label="选择岗位"><SelectValue placeholder={!organizationId ? "请先选择组织" : query.isLoading ? "正在加载岗位…" : "选择岗位（可空）"} /></SelectTrigger>
      <SelectContent>
        <SelectItem value="__none">不分配岗位</SelectItem>
        {unavailable && <SelectItem value="__retained" disabled>{value}（已停用或未登记）</SelectItem>}
        {options.map(option => <SelectItem key={option.id} value={option.id}>{option.name}</SelectItem>)}
      </SelectContent>
    </Select>
    {query.isError ? <div role="alert" className="flex items-center gap-2 text-xs text-destructive">岗位加载失败<Button type="button" variant="link" className="h-auto p-0 text-xs" onClick={() => void query.refetch()}>重试</Button></div>
      : organizationId && query.isSuccess && !options.length ? <p className="text-xs text-muted-foreground">该组织暂无可用岗位，请在岗位管理中新增。</p> : null}
  </div>
}
