"use client";

import * as React from "react";
import { Copy, Globe, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { AliasesResponse, atomicRequest, NodeConnection } from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface DomainsTabProps {
  host: string;
  node: NodeConnection;
  mcBindAddr: string;
}

export function DomainsTab({ host, node, mcBindAddr }: DomainsTabProps) {
  const [aliases, setAliases] = React.useState<string[]>([]);
  const [newAlias, setNewAlias] = React.useState("");
  const [busy, setBusy] = React.useState(false);

  const mcPort = mcBindAddr.split(":").pop() || "25565";
  const nodeHost = node.baseUrl
    .replace(/^https?:\/\//, "")
    .split(":")[0] || "127.0.0.1";

  const loadAliases = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<AliasesResponse>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/aliases`
      );
      setAliases(data.aliases);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadAliases();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadAliases]);

  const addAlias = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newAlias.trim().toLowerCase();
    if (!clean) return;
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/aliases`,
        { alias: clean }
      );
      toast.success(`Bound ${clean}`);
      setNewAlias("");
      await loadAliases();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const removeAlias = async (alias: string) => {
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}/aliases/${encodeURIComponent(
          alias
        )}`
      );
      toast.success(`Removed ${alias}`);
      await loadAliases();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const copyText = (val: string) => {
    navigator.clipboard.writeText(val);
    toast.success(`Copied ${val}`);
  };

  return (
    <div className="space-y-4">
      <Card className="py-4">
        <CardHeader className="px-4 pb-3 flex-row items-center justify-between space-y-0">
          <CardTitle className="text-sm flex items-center gap-1.5">
            <Globe className="size-4 text-sky-400" />
            SNI Virtual Hosts
          </CardTitle>
          <Badge variant="outline" className="font-mono text-xs">
            Port {mcPort} (Shared)
          </Badge>
        </CardHeader>
        <CardContent className="px-4 space-y-3">
          <form onSubmit={addAlias} className="flex gap-2">
            <Input
              value={newAlias}
              onChange={(e) => setNewAlias(e.target.value)}
              placeholder="play.customdomain.gg"
              className="h-8 font-mono text-xs"
            />
            <Button size="sm" type="submit" disabled={busy || !newAlias.trim()}>
              <Plus className="size-3.5 mr-1.5" />
              Bind Domain
            </Button>
          </form>

          <div className="rounded-lg border overflow-hidden">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Hostname</TableHead>
                  <TableHead className="w-[100px]">Type</TableHead>
                  <TableHead>DNS SRV Target</TableHead>
                  <TableHead className="w-[110px] text-right">Actions</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow>
                  <TableCell className="font-mono text-xs font-medium">
                    {host}
                  </TableCell>
                  <TableCell>
                    <Badge variant="default" className="text-[10px]">
                      Primary
                    </Badge>
                  </TableCell>
                  <TableCell className="font-mono text-[11px] text-muted-foreground">
                    _minecraft._tcp.{host} → 0 5 {mcPort} {nodeHost}
                  </TableCell>
                  <TableCell className="text-right">
                    <Button
                      size="icon-xs"
                      variant="ghost"
                      onClick={() => copyText(`${host}:${mcPort}`)}
                    >
                      <Copy className="size-3.5" />
                    </Button>
                  </TableCell>
                </TableRow>
                {aliases.map((al) => (
                  <TableRow key={al}>
                    <TableCell className="font-mono text-xs font-medium">
                      {al}
                    </TableCell>
                    <TableCell>
                      <Badge variant="secondary" className="text-[10px]">
                        Alias
                      </Badge>
                    </TableCell>
                    <TableCell className="font-mono text-[11px] text-muted-foreground">
                      _minecraft._tcp.{al} → 0 5 {mcPort} {nodeHost}
                    </TableCell>
                    <TableCell className="text-right">
                      <div className="inline-flex items-center gap-1">
                        <Button
                          size="icon-xs"
                          variant="ghost"
                          onClick={() => copyText(`${al}:${mcPort}`)}
                        >
                          <Copy className="size-3.5" />
                        </Button>
                        <Button
                          size="icon-xs"
                          variant="ghost"
                          onClick={() => void removeAlias(al)}
                        >
                          <Trash2 className="size-3.5 text-destructive" />
                        </Button>
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
