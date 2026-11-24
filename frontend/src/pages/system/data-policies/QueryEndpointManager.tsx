import { useMemo, useState } from "react";
import { Pencil, Settings2 } from "lucide-react";
import { dataPoliciesApi } from "@/api/data-policies";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ErrorState } from "@/components/states";
import { selectClass } from "./PolicyRules";
import { EntityTreePicker } from "@/components/EntityTreePicker";
import { queryMenuPickerTree } from "./menu-picker-tree";

type Fields = {
  applicationId: string;
  menuId: string;
  resource: string;
  action: string;
  name: string;
  status: "ENABLED" | "DISABLED";
};

type Candidate = {
  applicationId: string;
  applicationName: string;
  menuId: string;
  menuName: string;
  resource: string;
  action: string;
  name: string;
  method: "GET" | "POST";
  path: string;
  conditions: string[];
  binding?: string;
  status?: "ENABLED" | "DISABLED";
  implemented: boolean;
  configurable: boolean;
  configurationDrift: boolean;
  orphaned: boolean;
};

export function QueryEndpointManager({
  org,
  scope,
}: {
  org: string;
  scope: string;
}) {
  const client = useQueryClient();
  const catalog = useQuery({
    queryKey: ["data-policies", scope, org, "catalog"],
    queryFn: ({ signal }) => dataPoliciesApi.catalog(org, signal),
    retry: false,
  });
  const [fields, setFields] = useState<Fields | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const rows = useMemo<Candidate[]>(
    () =>
      catalog.data?.applications.flatMap((app) =>
        app.menus.flatMap((menu) =>
          menu.queries.map((query) => ({
            ...query,
            applicationId: app.id,
            applicationName: app.name,
            menuId: menu.id,
            menuName: menu.name,
          })),
        ),
      ) ?? [],
    [catalog.data],
  );
  const candidates = rows.filter(
    (row) => !row.orphaned && row.implemented && row.configurable,
  );
  const selectedCandidate = fields
    ? rows.find(
        (candidate) =>
          candidate.applicationId === fields.applicationId &&
          candidate.resource === fields.resource &&
          candidate.action === fields.action,
      )
    : undefined;
  const selectedConfigurable =
    selectedCandidate &&
    !selectedCandidate.orphaned &&
    selectedCandidate.implemented &&
    selectedCandidate.configurable &&
    !selectedCandidate.configurationDrift;
  const applicationMenus = queryMenuPickerTree(
    catalog.data?.applications
      .find((application) => application.id === fields?.applicationId)
      ?.menus ?? []);

  const update = (next: Partial<Fields>) =>
    setFields((old) => (old ? { ...old, ...next } : old));
  const openCandidate = (candidate: Candidate) => {
    setError("");
    setFields({
      applicationId: candidate.applicationId,
      menuId: candidate.menuId,
      resource: candidate.resource,
      action: candidate.action,
      name: candidate.name,
      status: candidate.status ?? "ENABLED",
    });
  };
  async function save() {
    if (!fields) return;
    setBusy(true);
    setError("");
    try {
      await dataPoliciesApi.saveQueryEndpoint(fields);
      await client.invalidateQueries({
        queryKey: ["data-policies", scope, org],
      });
      setFields(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "保存失败");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="space-y-4">
      <div className="rounded-xl border bg-card p-5">
        <h2 className="font-semibold">查询接口目录维护</h2>
        <p className="mt-1 text-sm text-muted-foreground">
          接口、方法、路径、条件集合、绑定和权限键均由后台声明。管理员只维护显示名称、菜单归属和启停状态。
        </p>
        <div className="mt-3 rounded-lg border bg-muted/30 p-4 text-sm leading-6">
          <strong>登记与执行分离：</strong>
          目录登记不会自动生成数据过滤代码；只有已接入运行时绑定的接口才能配置数据策略。
        </div>
      </div>
      {error && !fields && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      {catalog.isError ? (
        <ErrorState
          message={catalog.error.message}
          onRetry={() => catalog.refetch()}
        />
      ) : !catalog.data ? (
        <p>正在读取接口目录…</p>
      ) : (
        <div className="overflow-x-auto rounded-xl border bg-card">
          <table className="w-full min-w-[920px] text-sm">
            <thead className="bg-muted/40 text-left">
              <tr>
                <th className="p-3">接口名称</th>
                <th className="p-3">应用 / 菜单</th>
                <th className="p-3">后台声明请求</th>
                <th className="p-3">权限键</th>
                <th className="p-3">接入 / 配置状态</th>
                <th className="p-3">操作</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => (
                <tr
                  key={`${row.applicationId}:${row.resource}:${row.action}`}
                  className="border-t"
                >
                  <td className="p-3 font-medium">{row.name}</td>
                  <td className="p-3">
                    {row.applicationName} / {row.menuName}
                  </td>
                  <td className="p-3 font-mono text-xs">
                    {row.method} {row.path}
                  </td>
                  <td className="p-3 font-mono text-xs">
                    {row.resource} / {row.action}
                  </td>
                  <td className="p-3">
                    {row.orphaned ? (
                      <Badge variant="secondary">孤儿记录</Badge>
                    ) : row.implemented ? (
                      <Badge variant="outline">已实现</Badge>
                    ) : (
                      <Badge variant="secondary">仅登记</Badge>
                    )}
                    {row.configurationDrift && (
                      <Badge className="ml-2" variant="secondary">
                        配置漂移
                      </Badge>
                    )}
                    {row.status === "DISABLED" && (
                      <Badge className="ml-2" variant="secondary">
                        已停用
                      </Badge>
                    )}
                  </td>
                  <td className="p-3">
                    {row.orphaned ? (
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={row.status === "DISABLED"}
                        onClick={() => {
                          void dataPoliciesApi
                            .saveQueryEndpoint({
                              applicationId: row.applicationId,
                              menuId: row.menuId,
                              resource: row.resource,
                              action: row.action,
                              name: row.name,
                              status: "DISABLED",
                            })
                            .then(() =>
                              client.invalidateQueries({
                                queryKey: ["data-policies", scope, org],
                              }),
                            )
                            .catch((cause: unknown) =>
                              setError(
                                cause instanceof Error ? cause.message : "停用失败",
                              ),
                            );
                        }}
                      >
                        停用
                      </Button>
                    ) : (
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={
                          !row.implemented || !row.configurable || row.configurationDrift
                        }
                        onClick={() => openCandidate(row)}
                      >
                        <Pencil className="size-3.5" />
                        维护
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {!rows.length && (
            <p className="p-6 text-sm text-muted-foreground">
              后台尚未声明可配置查询接口。
            </p>
          )}
        </div>
      )}
      {fields && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open && !busy) setFields(null);
          }}
        >
          <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-2xl">
            <DialogHeader>
              <DialogTitle>
                <Settings2 className="mr-2 inline size-5" />
                维护查询接口
              </DialogTitle>
              <DialogDescription>
                接口契约来自后台注册表，本表单只保存目录管理信息。
              </DialogDescription>
            </DialogHeader>
            <div className="grid gap-4 sm:grid-cols-2">
              <label className="grid gap-1 text-sm">
                接口名称
                <Input
                  value={fields.name}
                  maxLength={100}
                  onChange={(event) => update({ name: event.target.value })}
                />
              </label>
              <div className="grid min-w-0 gap-1 text-sm">
                <span>所属菜单</span>
                <EntityTreePicker ariaLabel="查询接口所属菜单" placeholder="选择菜单" nodes={applicationMenus} value={fields.menuId} disabled={busy} onSelect={id => update({ menuId: id ?? "" })} />
              </div>
              <label className="grid gap-1 text-sm">
                状态
                <select
                  className={selectClass}
                  value={fields.status}
                  onChange={(event) =>
                    update({
                      status: event.target.value as "ENABLED" | "DISABLED",
                    })
                  }
                >
                  <option value="ENABLED">启用</option>
                  <option value="DISABLED">停用</option>
                </select>
              </label>
            </div>
            <div className="rounded-lg border bg-muted/30 p-4 text-sm">
              <div className="font-medium">{selectedCandidate?.name}</div>
              <div className="mt-2 font-mono text-xs text-muted-foreground">
                {selectedCandidate?.method} {selectedCandidate?.path}
              </div>
              <div className="mt-1 font-mono text-xs text-muted-foreground">
                {selectedCandidate?.resource} / {selectedCandidate?.action}
              </div>
              <div className="mt-2 text-xs text-muted-foreground">
                支持范围：{selectedCandidate?.conditions.join("、") || "由后台运行时定义"}
              </div>
            </div>
            {error && (
              <p role="alert" className="text-sm text-destructive">
                {error}
              </p>
            )}
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={busy} onClick={() => setFields(null)}>
                取消
              </Button>
              <Button
                disabled={busy || !selectedConfigurable || !fields.menuId}
                onClick={() => void save()}
              >
                保存
              </Button>
            </div>
          </DialogContent>
        </Dialog>
      )}
    </section>
  );
}
