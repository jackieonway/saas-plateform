import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { dataPoliciesApi } from "@/api/data-policies";
import { Button } from "@/components/ui/button";
import { ErrorState } from "@/components/states";
import { QueryDirectory, catalogQueries } from "./QueryDirectory";
import { PolicyEditor } from "./PolicyEditor";
import { OperationNotice } from "./PolicyConfirm";
import { usePolicyOperation } from "./usePolicyOperation";
import { useAuthorizedPaths } from "@/hooks/use-authorized-paths";
import { navigationPolicyCatalog } from "./query-navigation";

export function QueryWorkspace({
  org,
  path,
  scope,
  chooser,
}: {
  org: string;
  path: string;
  scope: string;
  chooser: ReactNode;
}) {
  const client = useQueryClient();
  const [selected, setSelected] = useState("");
  const [queryKey, setQueryKey] = useState("");
  const list = useQuery({
    queryKey: ["data-policies", scope, org, "all"],
    queryFn: async ({ signal }) => {
      const first = await dataPoliciesApi.list(org, 0, signal);
      const records = [...first.records];
      for (let offset = 50; offset < first.total; offset += 50) {
        const page = await dataPoliciesApi.list(org, offset, signal);
        if (page.version !== first.version || page.total !== first.total)
          throw new Error("策略读取期间发生变更，请刷新后重试");
        records.push(...page.records);
      }
      return { ...first, records };
    },
    retry: false,
  });
  const catalog = useQuery({
    queryKey: ["data-policies", scope, org, "catalog"],
    queryFn: ({ signal }) => dataPoliciesApi.catalog(org, signal),
    retry: false,
  });
  const navigation = useAuthorizedPaths({ enabled: catalog.isSuccess, applicationIds: catalog.data?.applications.map(app => app.id) });
  const visibleCatalog = catalog.data ? navigationPolicyCatalog(catalog.data, navigation.policyInput) : null;
  const navigationError = navigation.queries.find(query => query.isError)?.error ?? (navigation.permissionsQuery.isError ? navigation.permissionsQuery.error : null);
  const detail = useQuery({
    queryKey: ["data-policies", scope, org, "detail", selected],
    queryFn: ({ signal }) =>
      dataPoliciesApi.details(selected, org, false, signal),
    enabled: !!selected && selected !== "new",
    retry: false,
  });
  const op = usePolicyOperation(scope, org, () =>
    client.invalidateQueries({ queryKey: ["data-policies", scope, org] }),
  );
  const queries = visibleCatalog
    ? catalogQueries(visibleCatalog).filter(
        (query) =>
          query.status !== "DISABLED" &&
          (query as Record<string, unknown>).configurable !== false &&
          !query.orphaned,
      )
    : [];
  const query = queries.find((q) => q.key === queryKey) ?? queries[0];
  const row = detail.data?.snapshot.policies.find((p) => p.id === selected);
  const records =
    list.data?.records.filter(
      (p) =>
        p.application_id === query?.applicationId &&
        p.draft.some(
          (r) => r.resource === query?.resource && r.action === query?.action,
        ),
    ) ?? [];
  const busy = op.busy || !!op.pending;
  const choose = (id: string) => {
    op.clearReview();
    setSelected(id);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border bg-card p-3">
        {chooser}
        <span className="text-xs text-muted-foreground">
          应用 → 菜单 → 查询接口 → 数据范围
        </span>
      </div>
      <OperationNotice op={op} />
      {list.isError || catalog.isError || navigationError ? (
          <ErrorState
            message={(list.error ?? catalog.error ?? navigationError)?.message}
            onRetry={() => {
              void list.refetch();
              void catalog.refetch();
              navigation.queries.forEach(query => { void query.refetch() });
              void navigation.permissionsQuery.refetch();
            }}
          />
        ) : !list.data || !catalog.data || !visibleCatalog || !navigation.ready ? (
          <p role="status">正在读取查询接口目录…</p>
        ) : (
          <div className="grid min-w-0 gap-4 xl:grid-cols-[20rem_minmax(0,1fr)]">
            <aside className="max-h-[75vh] overflow-auto self-start">
              <QueryDirectory
                catalog={visibleCatalog}
                selected={query}
                disabled={busy}
                choose={(q) => {
                  choose("");
                  setQueryKey(q.key);
                }}
              />
            </aside>
            <div className="min-w-0 space-y-4">
              {query ? (
                <header className="space-y-2 rounded-xl border bg-card p-5">
                  <p className="text-xs text-muted-foreground">
                    {query.applicationName} / {query.menuName}
                  </p>
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <h2 className="text-lg font-semibold">{query.name}</h2>
                    <Button
                      disabled={!list.data.canManage || busy}
                      onClick={() => choose("new")}
                    >
                      <Plus className="size-4" />
                      新增接口策略
                    </Button>
                  </div>
                  <p className="break-all font-mono text-xs text-muted-foreground">
                    {query.method} {query.path}
                    {query.memberType &&
                      (query.memberType === "EMPLOYEE" ? " · 员工" : " · 客户")}
                  </p>
                  <p className="text-sm text-muted-foreground">
                    该查询接口独立配置数据范围，策略发布并关联岗位后生效。
                  </p>
                </header>
              ) : (
                <p className="rounded-xl border border-dashed p-6 text-sm">
                  暂无已接入数据过滤的查询接口。
                </p>
              )}
              {query && (
                <section
                  className="space-y-3 rounded-xl border bg-card p-4"
                  aria-label="接口策略"
                >
                  <h3 className="font-medium">
                    该接口的策略{" "}
                    <span className="text-muted-foreground">
                      {records.length}
                    </span>
                  </h3>
                  {!records.length && (
                    <p className="text-sm text-muted-foreground">
                      尚无该接口的策略，请新增数据范围。
                    </p>
                  )}
                  <div className="flex flex-wrap gap-2">
                    {records.map((p) => (
                      <Button
                        key={p.id}
                        variant={selected === p.id ? "default" : "outline"}
                        disabled={busy}
                        onClick={() => choose(p.id)}
                      >
                        {p.name} ·{" "}
                        {p.published_version === null
                          ? "未发布"
                          : `已发布 v${p.published_version}`}
                        {p.status === "DISABLED" ? " · 已停用" : ""}
                      </Button>
                    ))}
                  </div>
                </section>
              )}
              {query &&
                (selected === "new" ? (
                  <PolicyEditor
                    key={`new:${query.key}:${list.data.version}`}
                    focus={query}
                    catalog={catalog.data}
                    version={list.data.version}
                    path={path}
                    canEdit={list.data.canManage}
                    op={op}
                  />
                ) : detail.isError && selected ? (
                  <ErrorState
                    message={detail.error.message}
                    onRetry={() => detail.refetch()}
                  />
                ) : row && detail.data ? (
                  <PolicyEditor
                    key={`${row.id}:${query.key}:${detail.data.version}`}
                    focus={query}
                    row={row}
                    detail={detail.data}
                    catalog={catalog.data}
                    version={detail.data.version}
                    path={path}
                    canEdit={detail.data.canManage}
                    op={op}
                  />
                ) : (
                  <p className="rounded-lg border border-dashed p-8 text-sm text-muted-foreground">
                    {selected
                      ? "正在读取策略…"
                      : "选择接口策略，或新增该接口的数据范围。"}
                  </p>
                ))}
            </div>
          </div>
        )}
    </div>
  );
}
