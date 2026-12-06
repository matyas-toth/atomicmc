"use client";

import * as React from "react";
import {
  Copy,
  Flame,
  Moon,
  Send,
  Snowflake,
  Sun,
  Terminal,
  Trash2,
  Users,
} from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  formatBytes,
  GAMEMODE_LABELS,
  NodeConnection,
  TenantDetail,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import {
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface ConsoleEntry {
  ts: string;
  cmd: string;
  output: string;
}

interface ServerInspectorSheetProps {
  host: string | null;
  node: NodeConnection;
  mcBindAddr: string;
  onClose: () => void;
  onMutated: () => void;
}

export function ServerInspectorSheet({
  host,
  node,
  mcBindAddr,
  onClose,
  onMutated,
}: ServerInspectorSheetProps) {
  const [detail, setDetail] = React.useState<TenantDetail | null>(null);
  const [cmd, setCmd] = React.useState("");
  const [logs, setLogs] = React.useState<ConsoleEntry[]>([]);
  const [busy, setBusy] = React.useState(false);

  // Config editor fields
  const [motd, setMotd] = React.useState("");
  const [maxPlayers, setMaxPlayers] = React.useState("20");
  const [gamemode, setGamemode] = React.useState("1");

  const fetchDetail = React.useCallback(async () => {
    if (!host) return;
    try {
      const { data } = await atomicRequest<TenantDetail>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}`
      );
      setDetail(data);
    } catch {
      // handled silently on poll
    }
  }, [host, node]);

  React.useEffect(() => {
    if (!host) return;
    let active = true;
    atomicRequest<TenantDetail>(
      node,
      "GET",
      `/api/v1/tenants/${encodeURIComponent(host)}`
    )
      .then(({ data }) => {
        if (!active) return;
        setDetail(data);
        setMotd(data.summary.motd);
        setMaxPlayers(String(data.summary.max_players));
        setGamemode(String(data.summary.gamemode));
      })
      .catch(() => {});

    const id = setInterval(fetchDetail, 2000);
    return () => {
      active = false;
      clearInterval(id);
    };
  }, [host, node, fetchDetail]);

  const runCommand = async (rawCmd: string) => {
    if (!host || !rawCmd.trim()) return;
    setBusy(true);
    try {
      const { data } = await atomicRequest<{ output: string }>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/command`,
        { command: rawCmd.trim() }
      );
      const ts = new Date().toLocaleTimeString([], {
        hour12: false,
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      });
      setLogs((prev) => [
        ...prev,
        { ts, cmd: rawCmd.trim(), output: data.output },
      ]);
      setCmd("");
      fetchDetail();
      onMutated();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setBusy(false);
    }
  };

  const togglePower = async () => {
    if (!host || !detail) return;
    setBusy(true);
    try {
      if (detail.summary.state === "hot") {
        await atomicRequest(
          node,
          "POST",
          `/api/v1/tenants/${encodeURIComponent(host)}/hibernate`,
          { force: true }
        );
        toast.success(`${host} hibernated`);
      } else {
        const { data } = await atomicRequest<{ wake_ms: number }>(
          node,
          "POST",
          `/api/v1/tenants/${encodeURIComponent(host)}/wake`
        );
        toast.success(`${host} awake (${data.wake_ms} ms)`);
      }
      await fetchDetail();
      onMutated();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setBusy(false);
    }
  };

  const saveConfig = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!host) return;
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "PATCH",
        `/api/v1/tenants/${encodeURIComponent(host)}`,
        {
          motd,
          max_players: Math.max(1, Number(maxPlayers) || 20),
          gamemode: Number(gamemode),
        }
      );
      toast.success("Saved");
      await fetchDetail();
      onMutated();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const deleteTenant = async () => {
    if (!host) return;
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}`
      );
      toast.success(`Deleted ${host}`);
      onMutated();
      onClose();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const mcPort = mcBindAddr.split(":").pop() || "25565";
  const connectAddr = host ? `${host}:${mcPort}` : "";
  const isHot = detail?.summary.state === "hot";

  return (
    <Sheet open={!!host} onOpenChange={(open) => !open && onClose()}>
      <SheetContent
        side="right"
        className="w-full sm:max-w-xl p-0 flex flex-col gap-0"
      >
        <SheetHeader className="p-4 pr-12 border-b space-y-2">
          <div className="flex items-center gap-2 min-w-0">
            <SheetTitle className="font-mono text-sm truncate">
              {host}
            </SheetTitle>
            {detail && (
              <Badge
                variant={isHot ? "default" : "secondary"}
                className={
                  isHot
                    ? "bg-emerald-500/15 text-emerald-400 border-emerald-500/30"
                    : ""
                }
              >
                {isHot ? (
                  <Flame className="size-3 mr-1" />
                ) : (
                  <Snowflake className="size-3 mr-1" />
                )}
                {isHot ? "Hot" : "Frozen"}
              </Badge>
            )}
          </div>
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant={isHot ? "outline" : "default"}
              disabled={busy || !detail}
              onClick={togglePower}
            >
              {isHot ? (
                <>
                  <Snowflake className="size-3.5 mr-1.5" />
                  Hibernate
                </>
              ) : (
                <>
                  <Flame className="size-3.5 mr-1.5" />
                  Wake
                </>
              )}
            </Button>
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                navigator.clipboard.writeText(connectAddr);
                toast.success(`Copied ${connectAddr}`);
              }}
            >
              <Copy className="size-3.5 mr-1.5" />
              {connectAddr}
            </Button>
          </div>
        </SheetHeader>

        <Tabs
          defaultValue="console"
          className="flex-1 flex flex-col min-h-0 p-4 gap-3"
        >
          <TabsList className="w-full grid grid-cols-3">
            <TabsTrigger value="console">Console</TabsTrigger>
            <TabsTrigger value="state">
              State
              {detail && detail.players.length > 0 && (
                <Badge variant="secondary" className="ml-1.5 h-4 px-1 text-[10px]">
                  {detail.players.length}
                </Badge>
              )}
            </TabsTrigger>
            <TabsTrigger value="config">Config</TabsTrigger>
          </TabsList>

          <TabsContent
            value="console"
            className="flex-1 flex flex-col gap-3 min-h-0 mt-0"
          >
            <div className="flex flex-wrap gap-1.5">
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => runCommand("time day")}
              >
                <Sun className="size-3 mr-1" />
                Day
              </Button>
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => runCommand("time night")}
              >
                <Moon className="size-3 mr-1" />
                Night
              </Button>
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => runCommand("list")}
              >
                <Users className="size-3 mr-1" />
                List
              </Button>
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => runCommand("seed")}
              >
                Seed
              </Button>
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => runCommand("setblock 0 80 0 diamond_block")}
              >
                + Diamond Block
              </Button>
            </div>

            <ScrollArea className="flex-1 rounded-lg border bg-muted/30 p-3 font-mono text-xs min-h-[260px]">
              {logs.length === 0 ? (
                <div className="flex items-center gap-2 text-muted-foreground">
                  <Terminal className="size-3.5" />
                  <span>/say · /time · /setblock · /getblock · /list · /gamemode</span>
                </div>
              ) : (
                <div className="space-y-2">
                  {logs.map((entry, idx) => (
                    <div key={idx} className="space-y-0.5">
                      <div className="text-muted-foreground">
                        <span className="opacity-60 mr-2">{entry.ts}</span>
                        <span className="text-foreground">/{entry.cmd}</span>
                      </div>
                      <div className="text-emerald-400 pl-4">{entry.output}</div>
                    </div>
                  ))}
                </div>
              )}
            </ScrollArea>

            <form
              className="flex gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                runCommand(cmd);
              }}
            >
              <Input
                value={cmd}
                onChange={(e) => setCmd(e.target.value)}
                placeholder="say hello world"
                className="font-mono text-xs"
                disabled={busy}
              />
              <Button type="submit" size="sm" disabled={busy || !cmd.trim()}>
                <Send className="size-3.5" />
              </Button>
            </form>
          </TabsContent>

          <TabsContent value="state" className="flex-1 space-y-4 mt-0 overflow-auto">
            {detail && (
              <>
                <div className="grid grid-cols-3 gap-2">
                  {[
                    ["RAM", formatBytes(detail.summary.est_ram_bytes)],
                    [
                      "Players",
                      `${detail.summary.online_players}/${detail.summary.max_players}`,
                    ],
                    [
                      "Gamemode",
                      GAMEMODE_LABELS[detail.summary.gamemode] ??
                        String(detail.summary.gamemode),
                    ],
                    ["Mutations", detail.summary.total_mutations.toLocaleString()],
                    ["Mod Chunks", String(detail.summary.modified_chunks)],
                    ["Time", String(detail.summary.time_of_day)],
                    ["World Age", `${detail.summary.world_age}t`],
                    ["Mobs", String(detail.mobs_count)],
                    ["Saved Players", String(detail.offline_players_count)],
                  ].map(([k, v]) => (
                    <div key={k} className="rounded-lg border bg-card p-2.5">
                      <div className="text-[10px] uppercase tracking-wider text-muted-foreground">
                        {k}
                      </div>
                      <div className="font-mono text-sm font-semibold mt-0.5 truncate">
                        {v}
                      </div>
                    </div>
                  ))}
                </div>

                <div className="rounded-lg border bg-card p-2.5">
                  <div className="text-[10px] uppercase tracking-wider text-muted-foreground">
                    Seed
                  </div>
                  <div className="font-mono text-xs mt-0.5 break-all">
                    {detail.summary.seed}
                  </div>
                </div>

                <div className="rounded-lg border">
                  <Table>
                    <TableHeader>
                      <TableRow>
                        <TableHead>Player</TableHead>
                        <TableHead>Position</TableHead>
                        <TableHead>Mode</TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {detail.players.length === 0 ? (
                        <TableRow>
                          <TableCell
                            colSpan={3}
                            className="text-center text-muted-foreground py-6"
                          >
                            0 online
                          </TableCell>
                        </TableRow>
                      ) : (
                        detail.players.map((p) => (
                          <TableRow key={p.uuid}>
                            <TableCell className="font-mono text-xs font-medium">
                              {p.username}
                            </TableCell>
                            <TableCell className="font-mono text-xs text-muted-foreground">
                              {p.x}, {p.y}, {p.z}
                            </TableCell>
                            <TableCell className="text-xs">
                              {GAMEMODE_LABELS[p.gamemode] ?? p.gamemode}
                            </TableCell>
                          </TableRow>
                        ))
                      )}
                    </TableBody>
                  </Table>
                </div>
              </>
            )}
          </TabsContent>

          <TabsContent value="config" className="flex-1 space-y-4 mt-0">
            <form onSubmit={saveConfig} className="space-y-3">
              <div className="space-y-1.5">
                <Label htmlFor="cfg-motd">MOTD</Label>
                <Input
                  id="cfg-motd"
                  value={motd}
                  onChange={(e) => setMotd(e.target.value)}
                />
              </div>
              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1.5">
                  <Label htmlFor="cfg-max">Max Players</Label>
                  <Input
                    id="cfg-max"
                    type="number"
                    min={1}
                    max={500}
                    value={maxPlayers}
                    onChange={(e) => setMaxPlayers(e.target.value)}
                  />
                </div>
                <div className="space-y-1.5">
                  <Label>Gamemode</Label>
                  <Select
                    value={gamemode}
                    onValueChange={(v) => v && setGamemode(v)}
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="0">Survival</SelectItem>
                      <SelectItem value="1">Creative</SelectItem>
                      <SelectItem value="2">Adventure</SelectItem>
                      <SelectItem value="3">Spectator</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
              </div>
              <Button type="submit" size="sm" disabled={busy} className="w-full">
                Save Changes
              </Button>
            </form>

            <Separator />

            <div className="flex items-center justify-between">
              <span className="text-xs font-mono text-muted-foreground">
                {host}
              </span>
              <Button
                variant="destructive"
                size="sm"
                disabled={busy}
                onClick={deleteTenant}
              >
                <Trash2 className="size-3.5 mr-1.5" />
                Delete Server
              </Button>
            </div>
          </TabsContent>
        </Tabs>
      </SheetContent>
    </Sheet>
  );
}
