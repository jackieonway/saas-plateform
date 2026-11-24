import type { PolicyCatalog } from "@/api/data-policies"
import { Badge } from "@/components/ui/badge"
import { ChevronRight, ListFilter } from "lucide-react"
import { AppIcon } from "@/lib/icons"

export type QuerySelection = PolicyCatalog["applications"][number]["menus"][number]["queries"][number] & {
  key: string; applicationId: string; applicationName: string; menuId: string; menuName: string
}

export function catalogQueries(catalog: PolicyCatalog): QuerySelection[] {
  return catalog.applications.flatMap(app => app.menus.flatMap(menu => menu.queries.map(query => ({
    ...query, key: JSON.stringify([app.id, menu.id, query.method, query.path, query.resource, query.action]),
    applicationId: app.id, applicationName: app.name, menuId: menu.id, menuName: menu.name,
  }))))
}

export function QueryDirectory({ catalog, selected, disabled, choose }: {
  catalog: PolicyCatalog; selected?: QuerySelection; disabled: boolean; choose: (query: QuerySelection) => void
}) {
  const queries = catalogQueries(catalog).filter(
    (query) =>
      query.status !== "DISABLED" &&
      (query as Record<string, unknown>).configurable !== false &&
      !query.orphaned,
  )
  return <nav aria-label="应用、菜单与查询接口" className="space-y-3 rounded-xl border bg-card p-3">
    <div className="border-b px-2 pb-3"><h2 className="font-semibold">查询接口目录</h2><p className="mt-1 text-xs text-muted-foreground">选择菜单下的接口，配置可查询的数据范围。</p></div>
    {catalog.applications.map(app => {
      const appQueries = queries.filter(q => q.applicationId === app.id)
      function renderMenus(parent: string | null, ancestors: string[] = []): React.ReactElement[] {
        return app.menus.filter(menu => (menu.parentId && app.menus.some(m => m.id === menu.parentId) ? menu.parentId : null) === parent && !ancestors.includes(menu.id)).map(menu => {
          const children = renderMenus(menu.id, [...ancestors, menu.id])
          const menuQueries = appQueries.filter(q => q.menuId === menu.id)
          const title = <><AppIcon name={menu.icon} size={15} /><span className="min-w-0 flex-1 truncate">{menu.name}</span>{menu.type === "MENU" && <span className="shrink-0 text-[11px] text-muted-foreground">{menuQueries.length ? `${menuQueries.length} 个查询` : "未接入"}</span>}</>
          if (!children.length && !menuQueries.length) return <div key={menu.id} data-menu-id={menu.id} className="flex items-center gap-2 rounded-md py-2 pl-6 pr-2 text-sm">{title}</div>
          return <details key={menu.id} data-menu-id={menu.id} open className="group/menu">
            <summary className="flex cursor-pointer list-none items-center gap-2 rounded-md px-2 py-2 text-sm hover:bg-muted [&::-webkit-details-marker]:hidden"><ChevronRight className="size-3.5 shrink-0 transition-transform group-open/menu:rotate-90" />{title}</summary>
            <div className="ml-3 space-y-1 border-l pl-3">{menuQueries.map(query => <button type="button" key={query.key} disabled={disabled} aria-pressed={selected?.key === query.key} onClick={() => choose(query)} className="flex w-full items-center gap-2 rounded-md px-3 py-2 text-left text-sm transition-colors hover:bg-muted aria-pressed:bg-primary/10 aria-pressed:font-medium aria-pressed:text-primary disabled:opacity-50"><ListFilter className="size-3.5 shrink-0 opacity-60" />{query.name}</button>)}{children}</div>
          </details>
        })
      }
      return <details key={app.id} open className="rounded-lg border p-2">
        <summary className="cursor-pointer px-1 py-2 text-sm font-semibold">{app.name}<Badge className="ml-2" variant="outline">{appQueries.length} 个查询</Badge></summary>
        {app.menus.length ? renderMenus(null) : <p className="p-3 text-xs text-muted-foreground">暂无菜单。</p>}
        {!appQueries.length && <p className="p-3 text-xs text-muted-foreground">尚未登记已接入数据过滤的查询接口。</p>}
      </details>
    })}
  </nav>
}
