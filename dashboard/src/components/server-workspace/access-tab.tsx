"use client";

import * as React from "react";
import {
  Ban,
  Crown,
  Plus,
  ShieldCheck,
  Trash2,
  UserMinus,
} from "lucide-react";
import { toast } from "sonner";
import {
  AccessLists,
  AccessResponse,
  atomicRequest,
  GAMEMODE_LABELS,
  NodeConnection,
  TenantDetail,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface AccessTabProps {
  host: string;
  node: NodeConnection;
  detail: TenantDetail | null;
  onRefresh: () => void;
}

function nowSec(): number {
  return Math.floor(Date.now() / 1000);
}

export function AccessTab({ host, node, detail, onRefresh }: AccessTabProps) {
  const [whitelistEnabled, setWhitelistEnabled] = React.useState(false);
  const [lists, setLists] = React.useState<AccessLists>({
    whitelist: [],
    ops: [],
    banned: [],
  });
  const [wlName, setWlName] = React.useState("");
  const [opName, setOpName] = React.useState("");
  const [banName, setBanName] = React.useState("");
  const [banReason, setBanReason] = React.useState("");

  const loadAccess = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<AccessResponse>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/access`
      );
      setWhitelistEnabled(data.whitelist_enabled);
      setLists(data.access);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadAccess();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadAccess]);

  const saveAccess = async (nextWl: boolean, nextLists: AccessLists, msg: string) => {
    try {
      const { data } = await atomicRequest<AccessResponse>(
        node,
        "PUT",
        `/api/v1/tenants/${encodeURIComponent(host)}/access`,
        { whitelist_enabled: nextWl, access: nextLists }
      );
      setWhitelistEnabled(data.whitelist_enabled);
      setLists(data.access);
      toast.success(msg);
      onRefresh();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  };

  const runCmd = async (command: string) => {
    try {
      const { data } = await atomicRequest<{ output: string }>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/command`,
        { command }
      );
      toast.success(data.output || command);
      onRefresh();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  };

  const addWhitelist = (name: string) => {
    const clean = name.trim();
    if (!clean) return;
    if (lists.whitelist.some((w) => w.name.toLowerCase() === clean.toLowerCase())) {
      return;
    }
    const next: AccessLists = {
      ...lists,
      whitelist: [...lists.whitelist, { name: clean, added_at: nowSec() }],
    };
    setWlName("");
    void saveAccess(whitelistEnabled, next, `Whitelisted ${clean}`);
  };

  const addOp = (name: string) => {
    const clean = name.trim();
    if (!clean) return;
    if (lists.ops.some((o) => o.name.toLowerCase() === clean.toLowerCase())) {
      return;
    }
    const next: AccessLists = {
      ...lists,
      ops: [...lists.ops, { name: clean, level: 4, added_at: nowSec() }],
    };
    setOpName("");
    void saveAccess(whitelistEnabled, next, `Opped ${clean}`);
  };

  const addBan = (name: string, reason?: string) => {
    const clean = name.trim();
    if (!clean) return;
    if (lists.banned.some((b) => b.name.toLowerCase() === clean.toLowerCase())) {
      return;
    }
    const next: AccessLists = {
      ...lists,
      banned: [
        ...lists.banned,
        {
          name: clean,
          reason: (reason ?? "").trim() || "Banned by operator",
          created_at: nowSec(),
        },
      ],
    };
    setBanName("");
    setBanReason("");
    void saveAccess(whitelistEnabled, next, `Banned ${clean}`);
  };

  const players = detail?.players ?? [];

  return (
    <div className="space-y-4">
      {/* Live Players Table */}
      <Card className="py-0 overflow-hidden">
        <div className="flex items-center justify-between px-4 py-2.5 border-b">
          <div className="flex items-center gap-2">
            <span className="text-sm font-semibold">Online Players</span>
            <Badge variant="secondary" className="font-mono text-[11px]">
              {players.length} / {detail?.summary.max_players ?? 20}
            </Badge>
          </div>
          <div className="flex items-center gap-2">
            <Label htmlFor="wl-toggle" className="text-xs">
              Whitelist
            </Label>
            <Switch
              id="wl-toggle"
              checked={whitelistEnabled}
              onCheckedChange={(v) =>
                void saveAccess(
                  v,
                  lists,
                  v ? "Whitelist enabled" : "Whitelist disabled"
                )
              }
            />
          </div>
        </div>

        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Username</TableHead>
              <TableHead className="w-[160px]">Position</TableHead>
              <TableHead className="w-[100px]">Mode</TableHead>
              <TableHead className="w-[240px] text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {players.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={4}
                  className="h-20 text-center font-mono text-xs text-muted-foreground"
                >
                  No players online
                </TableCell>
              </TableRow>
            ) : (
              players.map((p) => (
                <TableRow key={p.uuid}>
                  <TableCell className="font-mono text-xs font-medium">
                    {p.username}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">
                    {Math.round(p.x)}, {Math.round(p.y)}, {Math.round(p.z)}
                  </TableCell>
                  <TableCell className="text-xs text-muted-foreground">
                    {GAMEMODE_LABELS[p.gamemode] ?? p.gamemode}
                  </TableCell>
                  <TableCell className="text-right">
                    <div className="inline-flex items-center gap-1">
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => addOp(p.username)}
                      >
                        <Crown className="size-3 mr-1" />
                        Op
                      </Button>
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => void runCmd(`kick ${p.username}`)}
                      >
                        <UserMinus className="size-3 mr-1" />
                        Kick
                      </Button>
                      <Button
                        size="xs"
                        variant="destructive"
                        onClick={() => {
                          addBan(p.username, "Banned from panel");
                          void runCmd(`kick ${p.username} Banned`);
                        }}
                      >
                        <Ban className="size-3 mr-1" />
                        Ban
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </Card>

      {/* 3-Column Access Lists */}
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-4">
        {/* Whitelist */}
        <Card className="py-4">
          <CardHeader className="px-4 pb-3 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm flex items-center gap-1.5">
              <ShieldCheck className="size-4 text-emerald-400" />
              Whitelist
            </CardTitle>
            <Badge variant="secondary" className="font-mono text-[10px]">
              {lists.whitelist.length}
            </Badge>
          </CardHeader>
          <CardContent className="px-4 space-y-3">
            <form
              className="flex gap-1.5"
              onSubmit={(e) => {
                e.preventDefault();
                addWhitelist(wlName);
              }}
            >
              <Input
                value={wlName}
                onChange={(e) => setWlName(e.target.value)}
                placeholder="Username"
                className="h-8 font-mono text-xs"
              />
              <Button size="sm" type="submit" disabled={!wlName.trim()}>
                <Plus className="size-3.5" />
              </Button>
            </form>
            <div className="space-y-1.5">
              {lists.whitelist.map((w) => (
                <div
                  key={w.name}
                  className="flex items-center justify-between rounded-md border px-2.5 py-1.5"
                >
                  <span className="font-mono text-xs truncate">{w.name}</span>
                  <Button
                    size="icon-xs"
                    variant="ghost"
                    onClick={() =>
                      void saveAccess(
                        whitelistEnabled,
                        {
                          ...lists,
                          whitelist: lists.whitelist.filter(
                            (x) => x.name !== w.name
                          ),
                        },
                        `Removed ${w.name}`
                      )
                    }
                  >
                    <Trash2 className="size-3" />
                  </Button>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>

        {/* Operators */}
        <Card className="py-4">
          <CardHeader className="px-4 pb-3 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm flex items-center gap-1.5">
              <Crown className="size-4 text-amber-400" />
              Operators
            </CardTitle>
            <Badge variant="secondary" className="font-mono text-[10px]">
              {lists.ops.length}
            </Badge>
          </CardHeader>
          <CardContent className="px-4 space-y-3">
            <form
              className="flex gap-1.5"
              onSubmit={(e) => {
                e.preventDefault();
                addOp(opName);
              }}
            >
              <Input
                value={opName}
                onChange={(e) => setOpName(e.target.value)}
                placeholder="Username"
                className="h-8 font-mono text-xs"
              />
              <Button size="sm" type="submit" disabled={!opName.trim()}>
                <Plus className="size-3.5" />
              </Button>
            </form>
            <div className="space-y-1.5">
              {lists.ops.map((o) => (
                <div
                  key={o.name}
                  className="flex items-center justify-between rounded-md border px-2.5 py-1.5"
                >
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="font-mono text-xs truncate">{o.name}</span>
                    <Badge variant="outline" className="font-mono text-[10px] px-1 py-0">
                      L{o.level}
                    </Badge>
                  </div>
                  <Button
                    size="icon-xs"
                    variant="ghost"
                    onClick={() =>
                      void saveAccess(
                        whitelistEnabled,
                        {
                          ...lists,
                          ops: lists.ops.filter((x) => x.name !== o.name),
                        },
                        `De-opped ${o.name}`
                      )
                    }
                  >
                    <Trash2 className="size-3" />
                  </Button>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>

        {/* Banned Players */}
        <Card className="py-4">
          <CardHeader className="px-4 pb-3 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm flex items-center gap-1.5">
              <Ban className="size-4 text-red-400" />
              Banned
            </CardTitle>
            <Badge variant="secondary" className="font-mono text-[10px]">
              {lists.banned.length}
            </Badge>
          </CardHeader>
          <CardContent className="px-4 space-y-3">
            <form
              className="space-y-1.5"
              onSubmit={(e) => {
                e.preventDefault();
                addBan(banName, banReason);
              }}
            >
              <div className="flex gap-1.5">
                <Input
                  value={banName}
                  onChange={(e) => setBanName(e.target.value)}
                  placeholder="Username"
                  className="h-8 font-mono text-xs"
                />
                <Button
                  size="sm"
                  variant="destructive"
                  type="submit"
                  disabled={!banName.trim()}
                >
                  <Plus className="size-3.5" />
                </Button>
              </div>
              <Input
                value={banReason}
                onChange={(e) => setBanReason(e.target.value)}
                placeholder="Reason (optional)"
                className="h-7 text-xs"
              />
            </form>
            <div className="space-y-1.5">
              {lists.banned.map((b) => (
                <div
                  key={b.name}
                  className="flex items-center justify-between rounded-md border px-2.5 py-1.5 gap-2"
                >
                  <div className="min-w-0">
                    <div className="font-mono text-xs truncate">{b.name}</div>
                    <div className="text-[11px] text-muted-foreground truncate">
                      {b.reason}
                    </div>
                  </div>
                  <Button
                    size="icon-xs"
                    variant="ghost"
                    onClick={() =>
                      void saveAccess(
                        whitelistEnabled,
                        {
                          ...lists,
                          banned: lists.banned.filter((x) => x.name !== b.name),
                        },
                        `Unbanned ${b.name}`
                      )
                    }
                  >
                    <Trash2 className="size-3" />
                  </Button>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
