import { useMemo, useState } from "react";
import { Pencil, Plus, Trash2 } from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  dataPoliciesApi,
  type PlatformQueryCatalog,
  type PlatformQueryEndpoint,
} from "@/api/data-policies";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { ErrorState } from "@/components/states";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { EntityTreePicker } from "@/components/EntityTreePicker";
import { queryMenuPickerTree } from "./menu-picker-tree";
import { selectClass } from "./PolicyRules";

type Draft = {
  applicationId: string;
  menuId: string;
  capabilityResource: string;
  capabilityAction: string;
  resource: string;
  action: string;
  name: string;
  method: "GET" | "POST";
  path: string;
};

export function PlatformQueryDirectory({ scope }: { scope: string }) {
  const client = useQueryClient();
  const catalog = useQuery({
    queryKey: ["data-policies", scope, "platform-query-catalog"],
    queryFn: ({ signal }) => dataPoliciesApi.platformQueryCatalog(signal),
    retry: false,
  });
  const [draft, setDraft] = useState<Draft | null>(null);
  const [deleting, setDeleting] = useState<PlatformQueryEndpoint | null>(null);
  const [editing, setEditing] = useState<PlatformQueryEndpoint | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const rows = useMemo(
    () =>
      catalog.data?.applications.flatMap((application) =>
        application.endpoints.map((endpoint) => ({
          ...endpoint,
          applicationName: application.name,
        })),
      ) ?? [],
    [catalog.data],
  );
  const application = catalog.data?.applications.find(
    (item) => item.id === draft?.applicationId,
  );
  const menus = queryMenuPickerTree(application?.menus ?? []);
  const editMenus = queryMenuPickerTree(catalog.data?.applications.find(item => item.id === editing?.applicationId)?.menus ?? []);

  const updateDraft = (next: Partial<Draft>) =>
    setDraft((current) => (current ? { ...current, ...next } : current));

  async function create() {
    if (!draft) return;
    setBusy(true);
    setError("");
    try {
      await dataPoliciesApi.createQueryEndpoint({
        applicationId: draft.applicationId,
        menuId: draft.menuId,
        name: draft.name,
        method: draft.method,
        path: draft.path,
        resource: draft.capabilityResource || draft.resource || undefined,
        action: draft.capabilityAction || draft.action || undefined,
        status: "ENABLED",
      });
      await client.invalidateQueries({
        queryKey: ["data-policies", scope, "platform-query-catalog"],
      });
      setDraft(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "新增接口失败");
    } finally {
      setBusy(false);
    }
  }

  async function saveEdit() {
    if (!editing) return;
    setBusy(true);
    setError("");
    try {
      await dataPoliciesApi.updatePlatformQueryEndpoint({
        applicationId: editing.applicationId,
        menuId: editing.menuId ?? "",
        name: editing.name,
        resource: editing.resource,
        action: editing.action,
        status: editing.status,
      });
      await client.invalidateQueries({ queryKey: ["data-policies", scope, "platform-query-catalog"] });
      setEditing(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "保存接口失败");
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    if (!deleting) return;
    setBusy(true);
    setError("");
    try {
      await dataPoliciesApi.deleteQueryEndpoint({
        applicationId: deleting.applicationId,
        resource: deleting.resource,
        action: deleting.action,
      });
      await client.invalidateQueries({
        queryKey: ["data-policies", scope, "platform-query-catalog"],
      });
      setDeleting(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "删除接口失败");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3 rounded-xl border bg-card p-5">
        <div>
          <h2 className="font-semibold">全平台查询接口目录</h2>
          <p className="mt-1 text-sm text-muted-foreground">
            统一维护所有应用的查询接口。权限键来自应用已声明 capability，方法和路径由平台管理员登记。
          </p>
        </div>
        <Button
          disabled={!catalog.data}
          onClick={() => {
            setError("");
            const first = catalog.data?.applications[0];
            const capability = first?.capabilities[0];
            setDraft({
              applicationId: first?.id ?? "",
              menuId: "",
              capabilityResource: capability?.resource ?? "",
              capabilityAction: capability?.action ?? "",
              resource: capability?.resource ?? "",
              action: capability?.action ?? "",
              name: "",
              method: "GET",
              path: "",
            });
          }}
        >
          <Plus className="size-4" /> 新增接口
        </Button>
      </div>
      {error && (
        <p role="alert" className="rounded-lg border border-destructive/30 bg-destructive/5 p-3 text-sm text-destructive">
          {error}
        </p>
      )}
      {catalog.isError ? (
        <ErrorState message={catalog.error.message} onRetry={() => catalog.refetch()} />
      ) : !catalog.data ? (
        <p>正在读取全平台接口目录…</p>
      ) : (
        <div className="overflow-x-auto rounded-xl border bg-card">
          <table className="w-full min-w-[980px] text-sm">
            <thead className="bg-muted/40 text-left">
              <tr>
                <th className="p-3">接口名称</th>
                <th className="p-3">应用</th>
                <th className="p-3">请求</th>
                <th className="p-3">权限键</th>
                <th className="p-3">来源 / 状态</th>
                <th className="p-3">操作</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => (
                <tr key={`${row.applicationId}:${row.resource}:${row.action}`} className="border-t">
                  <td className="p-3 font-medium">{row.name}</td>
                  <td className="p-3">{row.applicationName}</td>
                  <td className="p-3 font-mono text-xs">{row.method} {row.path}</td>
                  <td className="p-3 font-mono text-xs">{row.resource} / {row.action}</td>
                  <td className="p-3">
                    <Badge variant="outline">{row.builtin ? "平台内置" : row.declared ? "后台声明" : "平台登记"}</Badge>
                    {!row.capability && <Badge className="ml-2" variant="secondary">未声明数据权限能力</Badge>}
                    {row.status === "DISABLED" && <Badge className="ml-2" variant="secondary">已停用</Badge>}
                  </td>
                  <td className="p-3">
                    <div className="flex gap-2">
                      <Button variant="outline" size="sm" onClick={() => setEditing(row)}>
                        <Pencil className="size-3.5" /> 维护
                      </Button>
                      <Button variant="outline" size="sm" disabled={row.builtin || !row.registered} onClick={() => setDeleting(row)}>
                        <Trash2 className="size-3.5" /> 删除
                      </Button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {!rows.length && <p className="p-6 text-sm text-muted-foreground">暂无查询接口。</p>}
        </div>
      )}
      {draft && (
        <div className="fixed inset-0 z-50 grid place-items-center bg-black/40 p-4">
          <div className="w-full max-w-2xl space-y-4 rounded-xl border bg-background p-6 shadow-xl">
            <div>
              <h3 className="font-semibold">新增外部应用查询接口</h3>
              <p className="mt-1 text-sm text-muted-foreground">权限键必须来自应用已声明的数据权限能力。</p>
            </div>
            <div className="grid gap-4 sm:grid-cols-2">
              <label className="grid gap-1 text-sm">
                应用
                <select className={selectClass} value={draft.applicationId} onChange={(event) => {
                  const next = catalog.data?.applications.find((item) => item.id === event.target.value);
                  updateDraft({ applicationId: event.target.value, menuId: "", capabilityResource: next?.capabilities[0]?.resource ?? "", capabilityAction: next?.capabilities[0]?.action ?? "", resource: next?.capabilities[0]?.resource ?? "", action: next?.capabilities[0]?.action ?? "" });
                }}>
                  <option value="" disabled>选择应用</option>
                  {catalog.data?.applications.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                </select>
              </label>
              <div className="grid min-w-0 gap-1 text-sm">
                <span>所属菜单</span>
                <EntityTreePicker ariaLabel="新增接口所属菜单" placeholder="选择菜单" nodes={menus} value={draft.menuId} disabled={busy} onSelect={id => updateDraft({ menuId: id ?? "" })} />
              </div>
              <label className="grid gap-1 text-sm">
                数据权限能力
                <select className={selectClass} value={draft.capabilityResource && draft.capabilityAction ? `${draft.capabilityResource}:${draft.capabilityAction}` : ""} onChange={(event) => {
                  const [resource = "", action = ""] = event.target.value.split(":");
                  updateDraft({ capabilityResource: resource, capabilityAction: action, resource, action });
                }}>
                  <option value="">不关联数据权限能力</option>
                  {application?.capabilities.map((capability) => <option key={`${capability.resource}:${capability.action}`} value={`${capability.resource}:${capability.action}`}>{capability.resource} / {capability.action}</option>)}
                </select>
              </label>
              <label className="grid gap-1 text-sm">
                权限键 resource
                <Input value={draft.resource} placeholder="如 order" onChange={(event) => updateDraft({ resource: event.target.value })} />
              </label>
              <label className="grid gap-1 text-sm">
                权限键 action
                <Input value={draft.action} placeholder="如 read" onChange={(event) => updateDraft({ action: event.target.value })} />
              </label>
              <label className="grid gap-1 text-sm">
                接口名称
                <Input value={draft.name} maxLength={100} onChange={(event) => updateDraft({ name: event.target.value })} />
              </label>
              <label className="grid gap-1 text-sm">
                请求方法
                <select className={selectClass} value={draft.method} onChange={(event) => updateDraft({ method: event.target.value as "GET" | "POST" })}>
                  <option value="GET">GET</option>
                  <option value="POST">POST</option>
                </select>
              </label>
              <label className="grid gap-1 text-sm">
                请求路径
                <Input value={draft.path} placeholder="/api/orders" onChange={(event) => updateDraft({ path: event.target.value })} />
              </label>
            </div>
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={busy} onClick={() => setDraft(null)}>取消</Button>
              <Button disabled={busy || !draft.applicationId || !draft.menuId || !draft.name.trim() || !draft.path.startsWith("/")} onClick={() => void create()}>保存</Button>
            </div>
          </div>
        </div>
      )}
      {editing && (
        <div className="fixed inset-0 z-50 grid place-items-center bg-black/40 p-4">
          <div className="w-full max-w-lg space-y-4 rounded-xl border bg-background p-6 shadow-xl">
            <h3 className="font-semibold">维护查询接口</h3>
            <label className="grid gap-1 text-sm">
              接口名称
              <Input value={editing.name} maxLength={100} onChange={(event) => setEditing({ ...editing, name: event.target.value })} />
            </label>
            <div className="grid min-w-0 gap-1 text-sm">
              <span>所属菜单</span>
              <EntityTreePicker ariaLabel="维护接口所属菜单" placeholder="选择菜单" nodes={editMenus} value={editing.menuId} disabled={busy} onSelect={id => setEditing({ ...editing, menuId: id ?? "" })} />
            </div>
            <label className="grid gap-1 text-sm">
              状态
              <select className={selectClass} value={editing.status} onChange={(event) => setEditing({ ...editing, status: event.target.value as "ENABLED" | "DISABLED" })}>
                <option value="ENABLED">启用</option>
                <option value="DISABLED">停用</option>
              </select>
            </label>
            <div className="rounded-lg border bg-muted/30 p-3 font-mono text-xs text-muted-foreground">
              {editing.method} {editing.path}<br />{editing.resource} / {editing.action}
            </div>
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={busy} onClick={() => setEditing(null)}>取消</Button>
              <Button disabled={busy || !editing.name.trim() || !editing.menuId} onClick={() => void saveEdit()}>保存</Button>
            </div>
          </div>
        </div>
      )}
      <ConfirmDialog open={!!deleting} onOpenChange={(open) => { if (!open && !busy) setDeleting(null); }} title="删除查询接口？" description={deleting ? `将删除“${deleting.name}”。存在数据策略引用时系统会拒绝删除。` : undefined} loading={busy} onConfirm={() => void remove()} />
    </section>
  );
}
