"use client";

import * as React from "react";
import { Archive, Plus, RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  BackupSummary,
  formatBytes,
  formatEpochDateTime,
  NodeConnection,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface BackupsTabProps {
  host: string;
  node: NodeConnection;
  onRefresh: () => void;
}

export function BackupsTab({ host, node, onRefresh }: BackupsTabProps) {
  const [backups, setBackups] = React.useState<BackupSummary[]>([]);
  const [openCreate, setOpenCreate] = React.useState(false);
  const [name, setName] = React.useState("");
  const [busy, setBusy] = React.useState(false);
  const [restoreTarget, setRestoreTarget] = React.useState<BackupSummary | null>(
    null
  );

  const loadBackups = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<{ backups: BackupSummary[] }>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/backups`
      );
      setBackups(data.backups);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadBackups();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadBackups]);

  const createBackup = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const { data } = await atomicRequest<BackupSummary>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/backups`,
        { name: name.trim() }
      );
      toast.success(`Created ${data.name} (${formatBytes(data.size_bytes)})`);
      setName("");
      setOpenCreate(false);
      await loadBackups();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const restoreBackup = async (b: BackupSummary) => {
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/backups/${encodeURIComponent(
          b.id
        )}/restore`
      );
      toast.success(`Restored ${b.name}`);
      setRestoreTarget(null);
      onRefresh();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const deleteBackup = async (b: BackupSummary) => {
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}/backups/${encodeURIComponent(
          b.id
        )}`
      );
      toast.success(`Deleted ${b.name}`);
      await loadBackups();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const totalBytes = backups.reduce((acc, b) => acc + b.size_bytes, 0);

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Badge variant="outline" className="font-mono text-xs">
            {backups.length} snapshots
          </Badge>
          <Badge variant="secondary" className="font-mono text-xs">
            {formatBytes(totalBytes)} CoW total
          </Badge>
        </div>
        <Button
          size="sm"
          onClick={() => {
            setName("");
            setOpenCreate(true);
          }}
        >
          <Plus className="size-3.5 mr-1.5" />
          Create Backup
        </Button>
      </div>

      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Snapshot</TableHead>
              <TableHead className="w-[100px]">Deltas</TableHead>
              <TableHead className="w-[90px]">Players</TableHead>
              <TableHead className="w-[100px]">Size</TableHead>
              <TableHead className="w-[165px]">Created</TableHead>
              <TableHead className="w-[160px] text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {backups.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={6}
                  className="h-24 text-center font-mono text-xs text-muted-foreground"
                >
                  No CoW snapshots yet
                </TableCell>
              </TableRow>
            ) : (
              backups.map((b) => (
                <TableRow key={b.id}>
                  <TableCell>
                    <div className="flex items-center gap-2">
                      <Archive className="size-4 text-sky-400 shrink-0" />
                      <div className="min-w-0">
                        <div className="text-xs font-medium truncate">
                          {b.name}
                        </div>
                        <div className="font-mono text-[10px] text-muted-foreground truncate">
                          {b.id}
                        </div>
                      </div>
                    </div>
                  </TableCell>
                  <TableCell className="font-mono text-xs">
                    {b.block_deltas_count.toLocaleString()}
                  </TableCell>
                  <TableCell className="font-mono text-xs">
                    {b.players_count}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">
                    {formatBytes(b.size_bytes)}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">
                    {formatEpochDateTime(b.created_at)}
                  </TableCell>
                  <TableCell className="text-right">
                    <div className="inline-flex items-center gap-1">
                      <Button
                        size="xs"
                        variant="outline"
                        disabled={busy}
                        onClick={() => setRestoreTarget(b)}
                      >
                        <RotateCcw className="size-3 mr-1" />
                        Restore
                      </Button>
                      <Button
                        size="icon-xs"
                        variant="ghost"
                        disabled={busy}
                        onClick={() => void deleteBackup(b)}
                      >
                        <Trash2 className="size-3.5 text-destructive" />
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </Card>

      <Dialog open={openCreate} onOpenChange={setOpenCreate}>
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>Create CoW Snapshot</DialogTitle>
          </DialogHeader>
          <form onSubmit={createBackup} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="bk-name">Name</Label>
              <Input
                id="bk-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="pre-event-build"
                autoFocus
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpenCreate(false)}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={busy}>
                Create
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog
        open={Boolean(restoreTarget)}
        onOpenChange={(v) => {
          if (!v) setRestoreTarget(null);
        }}
      >
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>Restore {restoreTarget?.name}?</DialogTitle>
          </DialogHeader>
          <div className="font-mono text-xs text-muted-foreground">
            {restoreTarget?.id} · {restoreTarget?.block_deltas_count} deltas ·{" "}
            {restoreTarget ? formatBytes(restoreTarget.size_bytes) : ""}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => setRestoreTarget(null)}
            >
              Cancel
            </Button>
            <Button
              variant="destructive"
              disabled={busy}
              onClick={() => restoreTarget && void restoreBackup(restoreTarget)}
            >
              Restore Now
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
