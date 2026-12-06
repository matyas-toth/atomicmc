"use client";

import * as React from "react";
import {
  Activity,
  Archive,
  ArrowLeft,
  CalendarClock,
  Copy,
  Flame,
  FolderOpen,
  Globe,
  Play,
  RotateCw,
  Settings,
  SlidersHorizontal,
  Snowflake,
  Terminal,
  Users,
} from "lucide-react";
import { toast } from "sonner";
import { atomicRequest, NodeConnection, TenantDetail } from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AccessTab } from "@/components/server-workspace/access-tab";
import { ActivityTab } from "@/components/server-workspace/activity-tab";
import { BackupsTab } from "@/components/server-workspace/backups-tab";
import { ConsoleTab } from "@/components/server-workspace/console-tab";
import { DomainsTab } from "@/components/server-workspace/domains-tab";
import { FilesTab } from "@/components/server-workspace/files-tab";
import { PropertiesTab } from "@/components/server-workspace/properties-tab";
import { SchedulesTab } from "@/components/server-workspace/schedules-tab";
import { SettingsTab } from "@/components/server-workspace/settings-tab";

interface ServerWorkspaceProps {
  host: string;
  node: NodeConnection;
  mcBindAddr: string;
  onBack: () => void;
  onFleetMutated: () => void;
}

export function ServerWorkspace({
  host,
  node,
  mcBindAddr,
  onBack,
  onFleetMutated,
}: ServerWorkspaceProps) {
  const [detail, setDetail] = React.useState<TenantDetail | null>(null);
  const [powerBusy, setPowerBusy] = React.useState(false);

  const mcPort = mcBindAddr.split(":").pop() || "25565";

  const loadDetail = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<TenantDetail>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}`
      );
      setDetail(data);
    } catch {
      // handled by parent connection state
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadDetail();
    }, 0);
    const id = setInterval(() => {
      void loadDetail();
    }, 1500);
    return () => {
      clearTimeout(t0);
      clearInterval(id);
    };
  }, [loadDetail]);

  const refreshAll = React.useCallback(() => {
    void loadDetail();
    onFleetMutated();
  }, [loadDetail, onFleetMutated]);

  const wake = async () => {
    setPowerBusy(true);
    try {
      const { data } = await atomicRequest<{ wake_ms: number }>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/wake`
      );
      toast.success(`Started (${data.wake_ms} ms)`);
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setPowerBusy(false);
    }
  };

  const restart = async () => {
    setPowerBusy(true);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/restart`
      );
      toast.success("Restarted");
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setPowerBusy(false);
    }
  };

  const hibernate = async () => {
    setPowerBusy(true);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/hibernate`,
        { force: true }
      );
      toast.success("Hibernated (0 B RAM)");
      refreshAll();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setPowerBusy(false);
    }
  };

  const hot = detail?.summary.state === "hot";

  return (
    <div className="space-y-4">
      {/* Pterodactyl Server Header & Power Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 pb-1">
        <div className="flex items-center gap-2.5 min-w-0">
          <Button size="sm" variant="outline" onClick={onBack}>
            <ArrowLeft className="size-3.5 mr-1.5" />
            Fleet
          </Button>

          <div className="flex items-center gap-2 min-w-0">
            <span className="font-mono text-base font-semibold truncate">
              {host}
            </span>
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
            <Button
              size="xs"
              variant="ghost"
              className="font-mono text-xs text-muted-foreground hidden sm:inline-flex"
              onClick={() => {
                navigator.clipboard.writeText(`${host}:${mcPort}`);
                toast.success(`Copied ${host}:${mcPort}`);
              }}
            >
              <Copy className="size-3 mr-1" />
              :{mcPort}
            </Button>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <Button
            size="sm"
            variant={hot ? "outline" : "default"}
            disabled={powerBusy || hot}
            onClick={() => void wake()}
          >
            <Play className="size-3.5 mr-1.5" />
            Start
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={powerBusy}
            onClick={() => void restart()}
          >
            <RotateCw className="size-3.5 mr-1.5" />
            Restart
          </Button>
          <Button
            size="sm"
            variant={hot ? "destructive" : "outline"}
            disabled={powerBusy || !hot}
            onClick={() => void hibernate()}
          >
            <Snowflake className="size-3.5 mr-1.5" />
            Hibernate
          </Button>
        </div>
      </div>

      {/* 9-Tab Pterodactyl Workspace */}
      <Tabs defaultValue="console" className="space-y-4">
        <TabsList className="flex-wrap h-auto gap-0.5 p-1">
          <TabsTrigger value="console" className="gap-1.5 text-xs">
            <Terminal className="size-3.5" />
            Console
          </TabsTrigger>
          <TabsTrigger value="files" className="gap-1.5 text-xs">
            <FolderOpen className="size-3.5" />
            Files
          </TabsTrigger>
          <TabsTrigger value="players" className="gap-1.5 text-xs">
            <Users className="size-3.5" />
            Players
          </TabsTrigger>
          <TabsTrigger value="backups" className="gap-1.5 text-xs">
            <Archive className="size-3.5" />
            Backups
          </TabsTrigger>
          <TabsTrigger value="schedules" className="gap-1.5 text-xs">
            <CalendarClock className="size-3.5" />
            Schedules
          </TabsTrigger>
          <TabsTrigger value="domains" className="gap-1.5 text-xs">
            <Globe className="size-3.5" />
            Domains
          </TabsTrigger>
          <TabsTrigger value="properties" className="gap-1.5 text-xs">
            <SlidersHorizontal className="size-3.5" />
            Properties
          </TabsTrigger>
          <TabsTrigger value="activity" className="gap-1.5 text-xs">
            <Activity className="size-3.5" />
            Activity
          </TabsTrigger>
          <TabsTrigger value="settings" className="gap-1.5 text-xs">
            <Settings className="size-3.5" />
            Settings
          </TabsTrigger>
        </TabsList>

        <TabsContent value="console">
          <ConsoleTab
            host={host}
            node={node}
            detail={detail}
            onRefresh={refreshAll}
          />
        </TabsContent>

        <TabsContent value="files">
          <FilesTab host={host} node={node} onConfigSynced={refreshAll} />
        </TabsContent>

        <TabsContent value="players">
          <AccessTab
            host={host}
            node={node}
            detail={detail}
            onRefresh={refreshAll}
          />
        </TabsContent>

        <TabsContent value="backups">
          <BackupsTab host={host} node={node} onRefresh={refreshAll} />
        </TabsContent>

        <TabsContent value="schedules">
          <SchedulesTab host={host} node={node} onRefresh={refreshAll} />
        </TabsContent>

        <TabsContent value="domains">
          <DomainsTab host={host} node={node} mcBindAddr={mcBindAddr} />
        </TabsContent>

        <TabsContent value="properties">
          <PropertiesTab host={host} node={node} onRefresh={refreshAll} />
        </TabsContent>

        <TabsContent value="activity">
          <ActivityTab host={host} node={node} />
        </TabsContent>

        <TabsContent value="settings">
          <SettingsTab
            host={host}
            node={node}
            detail={detail}
            onRefresh={refreshAll}
            onDeleted={() => {
              onFleetMutated();
              onBack();
            }}
          />
        </TabsContent>
      </Tabs>
    </div>
  );
}
