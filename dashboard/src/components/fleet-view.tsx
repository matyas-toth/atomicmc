"use client";

import * as React from "react";
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  Copy,
  Database,
  Flame,
  HardDrive,
  MoreHorizontal,
  Play,
  Plus,
  Search,
  Server,
  Snowflake,
  Terminal,
  Trash2,
  Users,
  Zap,
} from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  formatBytes,
  formatCompact,
  GAMEMODE_LABELS,
  HypervisorMetrics,
  NodeConnection,
  TenantListPage,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  BulkProvisionDialog,
  LoadTestDialog,
  NewServerDialog,
} from "@/components/fleet-dialogs";
import { ServerInspectorSheet } from "@/components/server-inspector-sheet";

const PAGE_SIZE = 25;

interface FleetViewProps {
  node: NodeConnection;
  metrics: HypervisorMetrics | null;
  connected: boolean;
  onRefreshMetrics: () => void;
  openNewServer: boolean;
  setOpenNewServer: (v: boolean) => void;
  openBulk: boolean;
  setOpenBulk: (v: boolean) => void;
  onManageServer: (host: string) => void;
}

export function FleetView({
  node,
  metrics,
  connected,
  onRefreshMetrics,
  openNewServer,
  setOpenNewServer,
  openBulk,
  setOpenBulk,
  onManageServer,
}: FleetViewProps) {
  const [stateFilter, setStateFilter] = React.useState<"all" | "hot" | "frozen">("all");
  const [search, setSearch] = React.useState("");
  const [offset, setOffset] = React.useState(0);
  const [page, setPage] = React.useState<TenantListPage | null>(null);
  const [inspectHost, setInspectHost] = React.useState<string | null>(null);
  const [openLoadTest, setOpenLoadTest] = React.useState(false);
  const [busyHost, setBusyHost] = React.useState<string | null>(null);

  const loadTenants = React.useCallback(async () => {
    try {
      const params = new URLSearchParams({
        state: stateFilter,
        search,
        offset: String(offset),
        limit: String(PAGE_SIZE),
      });
      const { data } = await atomicRequest<TenantListPage>(
        node,
        "GET",
        `/api/v1/tenants?${params.toString()}`
      );
      setPage(data);
    } catch {
      // connection indicator handles offline state
    }
  }, [node, stateFilter, search, offset]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadTenants();
    }, 0);
    const id = setInterval(() => {
      void loadTenants();
    }, 1500);
    return () => {
      clearTimeout(t0);
      clearInterval(id);
    };
  }, [loadTenants]);

  const refreshAll = React.useCallback(() => {
    loadTenants();
    onRefreshMetrics();
  }, [loadTenants, onRefreshMetrics]);

  const wakeHost = async (host: string) => {
    setBusyHost(host);
    try {
      const { data } = await atomicRequest<{ wake_ms: number }>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/wake`
      );
      toast.success(`${host} awake (${data.wake_ms} ms)`);
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setBusyHost(null);
    }
  };

  const hibernateHost = async (host: string) => {
    setBusyHost(host);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/hibernate`,
        { force: true }
      );
      toast.success(`${host} hibernated`);
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setBusyHost(null);
    }
  };

  const deleteHost = async (host: string) => {
    setBusyHost(host);
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}`
      );
      toast.success(`Deleted ${host}`);
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setBusyHost(null);
    }
  };

  const hibernateAll = async () => {
    try {
      const { data } = await atomicRequest<{ hibernated: number }>(
        node,
        "POST",
        "/api/v1/fleet/hibernate-all",
        { force: true }
      );
      toast.success(`Hibernated ${data.hibernated} server(s)`);
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  };

  const flushStore = async () => {
    try {
      await atomicRequest(node, "POST", "/api/v1/fleet/flush");
      toast.success("WAL flushed");
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  };

  const wireTotal =
    (metrics?.wire_cache_hits ?? 0) + (metrics?.wire_cache_misses ?? 0);
  const wireHitPct =
    wireTotal > 0
      ? Math.round(((metrics?.wire_cache_hits ?? 0) / wireTotal) * 100)
      : 0;
  const msptPct = Math.min(100, ((metrics?.avg_mspt ?? 0) / 50) * 100);
  const mcPort = metrics?.bind_addr.split(":").pop() || "25565";

  const totalForFilter =
    stateFilter === "hot"
      ? (page?.active_total ?? 0)
      : stateFilter === "frozen"
        ? (page?.frozen_total ?? 0)
        : (page?.total_known ?? 0);

  return (
    <div className="space-y-4">
      {/* KPI Strip */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
        <Card className="py-3.5">
          <CardContent className="px-4 space-y-2">
            <div className="flex items-center justify-between text-xs text-muted-foreground">
              <span>Active / Fleet</span>
              <Server className="size-3.5" />
            </div>
            <div className="flex items-baseline justify-between gap-2">
              <span className="font-mono text-2xl font-semibold tracking-tight">
                {formatCompact(metrics?.active_tenants ?? 0)}
              </span>
              <span className="font-mono text-xs text-muted-foreground">
                / {formatCompact(metrics?.total_known_tenants ?? 0)}
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <Badge
                variant="secondary"
                className="font-mono text-[10px] px-1.5 py-0"
              >
                {formatCompact(metrics?.total_wakes ?? 0)} wakes
              </Badge>
              <Badge
                variant="secondary"
                className="font-mono text-[10px] px-1.5 py-0"
              >
                {formatCompact(metrics?.total_hibernations ?? 0)} hib
              </Badge>
            </div>
          </CardContent>
        </Card>

        <Card className="py-3.5">
          <CardContent className="px-4 space-y-2">
            <div className="flex items-center justify-between text-xs text-muted-foreground">
              <span>Players</span>
              <Users className="size-3.5" />
            </div>
            <div className="flex items-baseline justify-between gap-2">
              <span className="font-mono text-2xl font-semibold tracking-tight">
                {(metrics?.online_players ?? 0).toLocaleString()}
              </span>
              <Badge
                variant="outline"
                className="font-mono text-[10px] text-emerald-400 border-emerald-500/30"
              >
                {metrics ? `${(metrics.avg_wake_latency_us / 1000).toFixed(2)} ms wake` : "—"}
              </Badge>
            </div>
            <div className="font-mono text-[11px] text-muted-foreground">
              MC {metrics?.mc_version ?? "1.21.8"} · {metrics?.bind_addr ?? "127.0.0.1:25565"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-3.5">
          <CardContent className="px-4 space-y-2">
            <div className="flex items-center justify-between text-xs text-muted-foreground">
              <span>Tick Loop</span>
              <Activity className="size-3.5" />
            </div>
            <div className="flex items-baseline justify-between gap-2">
              <span className="font-mono text-2xl font-semibold tracking-tight">
                {metrics ? metrics.effective_tps.toFixed(1) : "—"}
                <span className="text-xs font-normal text-muted-foreground ml-1">
                  TPS
                </span>
              </span>
              <span className="font-mono text-xs text-muted-foreground">
                {metrics ? `${metrics.avg_mspt.toFixed(2)} ms` : "—"}
              </span>
            </div>
            <Progress value={msptPct} className="h-1.5" />
          </CardContent>
        </Card>

        <Card className="py-3.5">
          <CardContent className="px-4 space-y-2">
            <div className="flex items-center justify-between text-xs text-muted-foreground">
              <span>Memory &amp; WAL</span>
              <HardDrive className="size-3.5" />
            </div>
            <div className="flex items-baseline justify-between gap-2">
              <span className="font-mono text-2xl font-semibold tracking-tight">
                {formatBytes(metrics?.est_active_tenant_ram_bytes ?? 0)}
              </span>
              <span className="font-mono text-xs text-muted-foreground">
                {formatBytes(metrics?.storage_disk_bytes ?? 0)} disk
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <Badge
                variant="secondary"
                className="font-mono text-[10px] px-1.5 py-0"
              >
                {wireHitPct}% wire cache
              </Badge>
              <Badge
                variant="secondary"
                className="font-mono text-[10px] px-1.5 py-0"
              >
                {metrics?.section_resident_unique ?? 0} sections
              </Badge>
            </div>
          </CardContent>
        </Card>
      </div>

      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 flex-1 min-w-[260px]">
          <Tabs
            value={stateFilter}
            onValueChange={(v) => {
              setStateFilter(v as "all" | "hot" | "frozen");
              setOffset(0);
            }}
          >
            <TabsList>
              <TabsTrigger value="all" className="gap-1.5">
                All
                <span className="font-mono text-[10px] opacity-70">
                  {formatCompact(page?.total_known ?? 0)}
                </span>
              </TabsTrigger>
              <TabsTrigger value="hot" className="gap-1.5">
                Hot
                <span className="font-mono text-[10px] opacity-70">
                  {formatCompact(page?.active_total ?? 0)}
                </span>
              </TabsTrigger>
              <TabsTrigger value="frozen" className="gap-1.5">
                Frozen
                <span className="font-mono text-[10px] opacity-70">
                  {formatCompact(page?.frozen_total ?? 0)}
                </span>
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <div className="relative flex-1 max-w-xs">
            <Search className="size-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => {
                setSearch(e.target.value);
                setOffset(0);
              }}
              placeholder="Filter host..."
              className="pl-8 h-8 font-mono text-xs"
            />
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <Button
            size="sm"
            variant="outline"
            disabled={!connected}
            onClick={() => setOpenLoadTest(true)}
          >
            <Zap className="size-3.5 mr-1.5" />
            Swarm
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={!connected || (metrics?.active_tenants ?? 0) === 0}
            onClick={hibernateAll}
          >
            <Snowflake className="size-3.5 mr-1.5" />
            Hibernate All
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={!connected}
            onClick={flushStore}
          >
            <Database className="size-3.5 mr-1.5" />
            Flush
          </Button>
        </div>
      </div>

      {/* Fleet Table */}
      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Host</TableHead>
              <TableHead className="w-[110px]">State</TableHead>
              <TableHead className="w-[95px]">Players</TableHead>
              <TableHead className="w-[95px]">Mode</TableHead>
              <TableHead className="w-[95px]">Edits</TableHead>
              <TableHead className="w-[90px]">RAM</TableHead>
              <TableHead className="w-[155px] text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {!connected ? (
              <TableRow>
                <TableCell
                  colSpan={7}
                  className="h-32 text-center font-mono text-xs text-muted-foreground"
                >
                  Offline · {node.baseUrl}
                </TableCell>
              </TableRow>
            ) : !page || page.items.length === 0 ? (
              <TableRow>
                <TableCell colSpan={7} className="h-32 text-center">
                  <div className="flex items-center justify-center gap-2">
                    <Button
                      size="sm"
                      onClick={() => setOpenNewServer(true)}
                    >
                      <Plus className="size-3.5 mr-1.5" />
                      New Server
                    </Button>
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => setOpenBulk(true)}
                    >
                      Bulk Provision
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            ) : (
              page.items.map((t) => {
                const hot = t.state === "hot";
                const isBusy = busyHost === t.host;
                return (
                  <TableRow
                    key={t.host}
                    className="cursor-pointer"
                    onClick={() => onManageServer(t.host)}
                  >
                    <TableCell className="font-mono text-xs font-medium">
                      <div className="flex items-center gap-2">
                        <span>{t.host}</span>
                        {t.motd && t.motd !== `AtomicMC [${t.host}]` && (
                          <span className="text-muted-foreground font-sans truncate max-w-[200px]">
                            {t.motd}
                          </span>
                        )}
                      </div>
                    </TableCell>
                    <TableCell>
                      <Badge
                        variant={hot ? "default" : "secondary"}
                        className={
                          hot
                            ? "bg-emerald-500/15 text-emerald-400 border-emerald-500/30"
                            : ""
                        }
                      >
                        {hot ? (
                          <Flame className="size-3 mr-1" />
                        ) : (
                          <Snowflake className="size-3 mr-1" />
                        )}
                        {hot ? "Hot" : "Frozen"}
                      </Badge>
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      {t.online_players}/{t.max_players}
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {GAMEMODE_LABELS[t.gamemode] ?? t.gamemode}
                    </TableCell>
                    <TableCell className="font-mono text-xs text-muted-foreground">
                      {t.total_mutations > 0
                        ? t.total_mutations.toLocaleString()
                        : "0"}
                    </TableCell>
                    <TableCell className="font-mono text-xs text-muted-foreground">
                      {formatBytes(t.est_ram_bytes)}
                    </TableCell>
                    <TableCell
                      className="text-right"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <div className="inline-flex items-center gap-1">
                        <Button
                          size="xs"
                          variant={hot ? "outline" : "secondary"}
                          disabled={isBusy}
                          onClick={() =>
                            hot ? hibernateHost(t.host) : wakeHost(t.host)
                          }
                        >
                          {hot ? (
                            <Snowflake className="size-3 mr-1" />
                          ) : (
                            <Play className="size-3 mr-1" />
                          )}
                          {hot ? "Sleep" : "Wake"}
                        </Button>
                        <Button
                          size="icon-xs"
                          variant="ghost"
                          onClick={() => onManageServer(t.host)}
                        >
                          <Terminal className="size-3.5" />
                        </Button>
                        <DropdownMenu>
                          <DropdownMenuTrigger
                            render={
                              <Button size="icon-xs" variant="ghost" />
                            }
                          >
                            <MoreHorizontal className="size-3.5" />
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="end">
                            <DropdownMenuItem
                              onClick={() => onManageServer(t.host)}
                            >
                              <Terminal className="size-3.5 mr-2" />
                              Manage Server
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              onClick={() => setInspectHost(t.host)}
                            >
                              <Server className="size-3.5 mr-2" />
                              Quick Drawer
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              onClick={() => {
                                navigator.clipboard.writeText(
                                  `${t.host}:${mcPort}`
                                );
                                toast.success(`Copied ${t.host}:${mcPort}`);
                              }}
                            >
                              <Copy className="size-3.5 mr-2" />
                              Copy Address
                            </DropdownMenuItem>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem
                              variant="destructive"
                              onClick={() => deleteHost(t.host)}
                            >
                              <Trash2 className="size-3.5 mr-2" />
                              Delete
                            </DropdownMenuItem>
                          </DropdownMenuContent>
                        </DropdownMenu>
                      </div>
                    </TableCell>
                  </TableRow>
                );
              })
            )}
          </TableBody>
        </Table>

        {/* Compact Pagination Footer */}
        {page && totalForFilter > PAGE_SIZE && (
          <div className="flex items-center justify-between px-4 py-2 border-t text-xs text-muted-foreground">
            <span className="font-mono">
              {offset + 1}–{Math.min(offset + PAGE_SIZE, totalForFilter)} /{" "}
              {totalForFilter.toLocaleString()}
            </span>
            <div className="flex items-center gap-1">
              <Button
                size="icon-xs"
                variant="outline"
                disabled={offset === 0}
                onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
              >
                <ChevronLeft className="size-3.5" />
              </Button>
              <Button
                size="icon-xs"
                variant="outline"
                disabled={offset + PAGE_SIZE >= totalForFilter}
                onClick={() => setOffset(offset + PAGE_SIZE)}
              >
                <ChevronRight className="size-3.5" />
              </Button>
            </div>
          </div>
        )}
      </Card>

      <ServerInspectorSheet
        key={inspectHost ?? "closed"}
        host={inspectHost}
        node={node}
        mcBindAddr={metrics?.bind_addr ?? "127.0.0.1:25565"}
        onClose={() => setInspectHost(null)}
        onMutated={refreshAll}
      />

      <NewServerDialog
        open={openNewServer}
        onOpenChange={setOpenNewServer}
        node={node}
        onCreated={refreshAll}
      />

      <BulkProvisionDialog
        open={openBulk}
        onOpenChange={setOpenBulk}
        node={node}
        onProvisioned={refreshAll}
      />

      <LoadTestDialog
        open={openLoadTest}
        onOpenChange={setOpenLoadTest}
        node={node}
        onStarted={refreshAll}
      />
    </div>
  );
}
