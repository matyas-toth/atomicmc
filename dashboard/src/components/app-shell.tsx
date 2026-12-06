"use client";

import * as React from "react";
import {
  Atom,
  BarChart3,
  Code2,
  Layers,
  Moon,
  Plus,
  Server,
  Settings2,
  Sun,
} from "lucide-react";
import { useTheme } from "next-themes";
import {
  atomicRequest,
  DEFAULT_NODE,
  formatCompact,
  formatUptime,
  HypervisorMetrics,
  NodeConnection,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { ApiConsoleView } from "@/components/api-console-view";
import { EconomicsView } from "@/components/economics-view";
import { NodeSettingsDialog } from "@/components/fleet-dialogs";
import { FleetView } from "@/components/fleet-view";
import { ServerWorkspace } from "@/components/server-workspace/server-workspace";

type NavSection = "fleet" | "economics" | "api";

const STORAGE_KEY = "atomicmc_node_v1";

export function AppShell() {
  const { theme, setTheme } = useTheme();
  const [section, setSection] = React.useState<NavSection>("fleet");
  const [node, setNode] = React.useState<NodeConnection>(() => {
    if (typeof window !== "undefined") {
      try {
        const saved = localStorage.getItem(STORAGE_KEY);
        if (saved) {
          const parsed = JSON.parse(saved) as NodeConnection;
          if (parsed.baseUrl) return parsed;
        }
      } catch {
        // ignore storage errors
      }
    }
    return DEFAULT_NODE;
  });
  const [metrics, setMetrics] = React.useState<HypervisorMetrics | null>(null);
  const [connected, setConnected] = React.useState(false);

  const [openNewServer, setOpenNewServer] = React.useState(false);
  const [openBulk, setOpenBulk] = React.useState(false);
  const [openNodeCfg, setOpenNodeCfg] = React.useState(false);
  const [selectedServerHost, setSelectedServerHost] = React.useState<
    string | null
  >(null);

  const updateNode = (next: NodeConnection) => {
    setNode(next);
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch {
      // ignore
    }
  };

  const fetchMetrics = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<HypervisorMetrics>(
        node,
        "GET",
        "/api/v1/metrics"
      );
      setMetrics(data);
      setConnected(true);
    } catch {
      setConnected(false);
    }
  }, [node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void fetchMetrics();
    }, 0);
    const id = setInterval(() => {
      void fetchMetrics();
    }, 1500);
    return () => {
      clearTimeout(t0);
      clearInterval(id);
    };
  }, [fetchMetrics]);

  const navItems: { id: NavSection; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
    { id: "fleet", label: "Fleet", icon: Server },
    { id: "economics", label: "Economics", icon: BarChart3 },
    { id: "api", label: "Hosting API", icon: Code2 },
  ];

  return (
    <div className="min-h-screen flex bg-background text-foreground">
      {/* Sidebar */}
      <aside className="w-56 shrink-0 border-r bg-card/40 flex flex-col justify-between p-3 sticky top-0 h-screen">
        <div className="space-y-4">
          <div className="flex items-center gap-2 px-2 py-1">
            <div className="size-7 rounded-md bg-primary text-primary-foreground flex items-center justify-center">
              <Atom className="size-4" />
            </div>
            <span className="font-semibold tracking-tight text-sm">
              AtomicMC
            </span>
            <Badge
              variant="outline"
              className="ml-auto font-mono text-[10px] px-1.5 py-0"
            >
              1.21.8
            </Badge>
          </div>

          <nav className="space-y-1">
            {navItems.map((item) => {
              const Icon = item.icon;
              const active = section === item.id;
              return (
                <Button
                  key={item.id}
                  variant={active ? "secondary" : "ghost"}
                  size="sm"
                  className="w-full justify-start"
                  onClick={() => {
                    setSection(item.id);
                    setSelectedServerHost(null);
                  }}
                >
                  <Icon className="size-4 mr-2" />
                  {item.label}
                </Button>
              );
            })}
          </nav>
        </div>

        <div className="space-y-2">
          <Separator />
          <button
            type="button"
            onClick={() => setOpenNodeCfg(true)}
            className="w-full rounded-lg border bg-card p-2.5 text-left hover:bg-muted/50 transition-colors space-y-1.5"
          >
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-1.5">
                <span
                  className={`size-2 rounded-full ${
                    connected ? "bg-emerald-500" : "bg-red-500"
                  }`}
                />
                <span className="text-xs font-medium">
                  {connected ? "Connected" : "Offline"}
                </span>
              </div>
              <Settings2 className="size-3.5 text-muted-foreground" />
            </div>
            <div className="font-mono text-[10px] text-muted-foreground truncate">
              {node.baseUrl.replace(/^https?:\/\//, "")}
            </div>
            {metrics && connected && (
              <div className="font-mono text-[10px] text-muted-foreground">
                up {formatUptime(metrics.uptime_secs)}
              </div>
            )}
          </button>
        </div>
      </aside>

      {/* Main Content */}
      <div className="flex-1 flex flex-col min-w-0">
        <header className="h-14 border-b px-6 flex items-center justify-between gap-4 shrink-0">
          <div className="flex items-center gap-3">
            <h1 className="text-sm font-semibold">
              {selectedServerHost
                ? selectedServerHost
                : navItems.find((n) => n.id === section)?.label}
            </h1>
            {metrics && connected && (
              <div className="hidden md:flex items-center gap-1.5">
                <Badge
                  variant="outline"
                  className="font-mono text-[11px] text-emerald-400 border-emerald-500/30"
                >
                  {metrics.effective_tps.toFixed(1)} TPS
                </Badge>
                <Badge variant="outline" className="font-mono text-[11px]">
                  {metrics.avg_mspt.toFixed(2)} ms
                </Badge>
                <Badge variant="outline" className="font-mono text-[11px]">
                  {formatCompact(metrics.active_tenants)} /{" "}
                  {formatCompact(metrics.total_known_tenants)}
                </Badge>
              </div>
            )}
          </div>

          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              disabled={!connected}
              onClick={() => {
                setSelectedServerHost(null);
                setSection("fleet");
                setOpenBulk(true);
              }}
            >
              <Layers className="size-3.5 mr-1.5" />
              Bulk
            </Button>
            <Button
              size="sm"
              disabled={!connected}
              onClick={() => {
                setSelectedServerHost(null);
                setSection("fleet");
                setOpenNewServer(true);
              }}
            >
              <Plus className="size-3.5 mr-1.5" />
              New Server
            </Button>
            <Button
              size="icon-sm"
              variant="ghost"
              onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
            >
              <Sun className="size-4 rotate-0 scale-100 transition-all dark:-rotate-90 dark:scale-0" />
              <Moon className="absolute size-4 rotate-90 scale-0 transition-all dark:rotate-0 dark:scale-100" />
            </Button>
          </div>
        </header>

        <main className="flex-1 p-6 max-w-[1400px] w-full mx-auto">
          {selectedServerHost ? (
            <ServerWorkspace
              key={selectedServerHost}
              host={selectedServerHost}
              node={node}
              mcBindAddr={metrics?.bind_addr ?? "127.0.0.1:25565"}
              onBack={() => setSelectedServerHost(null)}
              onFleetMutated={fetchMetrics}
            />
          ) : (
            <>
              {section === "fleet" && (
                <FleetView
                  node={node}
                  metrics={metrics}
                  connected={connected}
                  onRefreshMetrics={fetchMetrics}
                  openNewServer={openNewServer}
                  setOpenNewServer={setOpenNewServer}
                  openBulk={openBulk}
                  setOpenBulk={setOpenBulk}
                  onManageServer={(h) => setSelectedServerHost(h)}
                />
              )}
              {section === "economics" && <EconomicsView />}
              {section === "api" && <ApiConsoleView node={node} />}
            </>
          )}
        </main>
      </div>

      <NodeSettingsDialog
        open={openNodeCfg}
        onOpenChange={setOpenNodeCfg}
        node={node}
        onSave={updateNode}
      />
    </div>
  );
}
