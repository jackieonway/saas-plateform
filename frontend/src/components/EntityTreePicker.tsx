import * as React from "react"
import { Building2, ChevronDown, ChevronRight, Layers, Search } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { ScrollArea } from "@/components/ui/scroll-area"
import { EmptyState } from "@/components/states"
import { cn } from "@/lib/utils"

export interface PickerNode {
  id: string
  name: string
  code?: string
  status?: string
  children?: PickerNode[]
  selectable?: boolean
}

/** 按名称过滤树(命中节点的父链保留) */
export function filterTree<T extends PickerNode>(nodes: T[], keyword: string): T[] {
  if (!keyword.trim()) return nodes
  const kw = keyword.trim().toLowerCase()
  const walk = (list: T[]): T[] => {
    const out: T[] = []
    for (const n of list) {
      const hit = n.name.toLowerCase().includes(kw) || (n.code ?? "").toLowerCase().includes(kw)
      const subs = n.children ? walk(n.children as T[]) : []
      if (hit || subs.length > 0) {
        out.push({ ...n, children: subs.length > 0 ? subs : hit ? (n.children ?? []) : subs })
      }
    }
    return out
  }
  return walk(nodes)
}

export function flattenPicker<T extends PickerNode>(nodes: T[], out: T[] = []): T[] {
  for (const n of nodes) {
    out.push(n)
    if (n.children) flattenPicker(n.children as T[], out)
  }
  return out
}

/** 树形选择器(Popover) */
export function EntityTreePicker({
  nodes,
  value,
  onSelect,
  placeholder = "选择组织",
  className,
  allowClear = true,
  emptyText = "暂无数据",
  icon,
  disabled,
  ariaLabel,
  selectedLabel,
}: {
  nodes: PickerNode[]
  value?: string | null
  onSelect: (id: string | null) => void
  placeholder?: string
  className?: string
  allowClear?: boolean
  emptyText?: string
  icon?: React.ReactNode
  disabled?: boolean
  ariaLabel?: string
  selectedLabel?: string
}) {
  const [open, setOpen] = React.useState(false)
  const [keyword, setKeyword] = React.useState("")

  const findName = (list: PickerNode[], id: string | null): string | null => {
    if (!id) return null
    for (const n of list) {
      if (n.id === id) return n.name
      const sub = n.children ? findName(n.children, id) : null
      if (sub) return sub
    }
    return null
  }
  const selectedName = findName(nodes, value ?? null)
  const shown = React.useMemo(() => filterTree(nodes, keyword), [nodes, keyword])

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          role="combobox"
          aria-label={ariaLabel ?? placeholder}
          aria-expanded={open}
          disabled={disabled}
          className={cn("h-9 w-full justify-between font-normal", !selectedName && "text-muted-foreground", className)}
        >
          <span className="flex min-w-0 items-center gap-2">
            {icon ?? <Building2 className="size-4 shrink-0 text-muted-foreground" />}
            <span className="truncate" title={selectedLabel ?? selectedName ?? undefined}>{selectedLabel ?? selectedName ?? placeholder}</span>
          </span>
          <ChevronDown className="size-4 shrink-0 opacity-50" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[min(20rem,calc(100vw-2rem))] p-0">
        <div className="flex items-center gap-2 border-b px-3 py-2">
          <Search className="size-4 shrink-0 text-muted-foreground" />
          <Input
            value={keyword}
            onChange={(e) => setKeyword(e.target.value)}
            placeholder="搜索名称 / 编码"
            className="h-7 border-0 shadow-none focus-visible:ring-0"
          />
        </div>
        <ScrollArea className="h-64">
          <div className="p-1.5" role="tree" aria-label={ariaLabel ?? placeholder}>
            {allowClear && value && (
              <button
                type="button"
                className="w-full rounded-md px-2 py-1.5 text-left text-sm text-muted-foreground hover:bg-accent"
                onClick={() => {
                  onSelect(null)
                  setOpen(false)
                }}
              >
                清除选择
              </button>
            )}
            {shown.length === 0 ? (
              <EmptyState title={emptyText} description="换个关键词试试" className="py-8" icon={<Layers className="size-5" />} />
            ) : (
              shown.map((n) => (
                <PickerRow
                  key={n.id}
                  node={n}
                  depth={0}
                  selectedId={value ?? null}
                  onSelect={(id) => {
                    onSelect(id)
                    setOpen(false)
                  }}
                  forceOpen={!!keyword.trim()}
                />
              ))
            )}
          </div>
        </ScrollArea>
      </PopoverContent>
    </Popover>
  )
}

function PickerRow({
  node,
  depth,
  selectedId,
  onSelect,
  forceOpen = false,
}: {
  node: PickerNode
  depth: number
  selectedId: string | null
  onSelect: (id: string) => void
  forceOpen?: boolean
}) {
  const [open, setOpen] = React.useState(depth < 2 || flattenPicker(node.children ?? []).some(n => n.id === selectedId))
  const hasChildren = !!node.children && node.children.length > 0
  const active = selectedId === node.id
  return (
    <div role="treeitem" aria-selected={node.selectable !== false ? active : undefined} aria-expanded={hasChildren ? forceOpen || open : undefined}>
      <div
        className={cn(
          "flex w-full items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-sm transition-colors",
          active ? "bg-primary/10 font-medium text-primary" : "hover:bg-accent",
        )}
        style={{ paddingLeft: depth * 14 + 8 }}
      >
        {hasChildren ? (
          <button
            type="button"
            aria-label={`${open || forceOpen ? "折叠" : "展开"}${node.name}`}
            aria-expanded={open || forceOpen}
            className="flex size-4 shrink-0 items-center justify-center text-muted-foreground"
            onClick={(e) => {
              e.stopPropagation()
              setOpen((o) => !o)
            }}
          >
            {open || forceOpen ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
          </button>
        ) : (
          <span className="w-4 shrink-0" />
        )}
        {node.selectable === false ? <span className="min-w-0 flex-1 truncate font-medium text-muted-foreground">{node.name}</span> : <button type="button" className="min-w-0 flex-1 truncate text-left" onClick={() => onSelect(node.id)}>{node.name}</button>}
        {node.code && <span className="ml-auto shrink-0 font-mono text-xs text-muted-foreground/60">{node.code}</span>}
      </div>
      {hasChildren && (open || forceOpen) && (
        <div role="group">
          {node.children!.map((c) => (
            <PickerRow key={c.id} node={c} depth={depth + 1} selectedId={selectedId} onSelect={onSelect} forceOpen={forceOpen} />
          ))}
        </div>
      )}
    </div>
  )
}
