"use client";

import * as React from "react";
import { Play, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  formatEpochDateTime,
  NodeConnection,
  ScheduleTask,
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
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface SchedulesTabProps {
  host: string;
  node: NodeConnection;
  onRefresh: () => void;
}

const INTERVAL_PRESETS = [
  { label: "1m", secs: 60 },
  { label: "5m", secs: 300 },
  { label: "15m", secs: 900 },
  { label: "1h", secs: 3600 },
  { label: "6h", secs: 21600 },
  { label: "24h", secs: 86400 },
];

function formatInterval(secs: number): string {
  if (secs % 86400 === 0) return `Every ${secs / 86400}d`;
  if (secs % 3600 === 0) return `Every ${secs / 3600}h`;
  if (secs % 60 === 0) return `Every ${secs / 60}m`;
  return `Every ${secs}s`;
}

export function SchedulesTab({ host, node, onRefresh }: SchedulesTabProps) {
  const [tasks, setTasks] = React.useState<ScheduleTask[]>([]);
  const [openCreate, setOpenCreate] = React.useState(false);
  const [name, setName] = React.useState("");
  const [intervalSecs, setIntervalSecs] = React.useState("3600");
  const [action, setAction] = React.useState("backup");
  const [payload, setPayload] = React.useState("");
  const [busy, setBusy] = React.useState(false);

  const loadTasks = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<{ schedules: ScheduleTask[] }>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/schedules`
      );
      setTasks(data.schedules);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadTasks();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadTasks]);

  const createTask = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      await atomicRequest<ScheduleTask>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/schedules`,
        {
          id: "",
          name: name.trim() || `${action} task`,
          interval_secs: Math.max(10, Number(intervalSecs) || 300),
          action,
          payload: payload.trim(),
          enabled: true,
          last_run_epoch: null,
          last_output: null,
        }
      );
      toast.success("Schedule saved");
      setOpenCreate(false);
      await loadTasks();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const toggleEnabled = async (t: ScheduleTask, enabled: boolean) => {
    try {
      await atomicRequest<ScheduleTask>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/schedules`,
        { ...t, enabled }
      );
      await loadTasks();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const runNow = async (t: ScheduleTask) => {
    setBusy(true);
    try {
      const { data } = await atomicRequest<ScheduleTask>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/schedules/${encodeURIComponent(
          t.id
        )}/run`
      );
      toast.success(data.last_output || `Executed ${t.name}`);
      await loadTasks();
      onRefresh();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const deleteTask = async (t: ScheduleTask) => {
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}/schedules/${encodeURIComponent(
          t.id
        )}`
      );
      toast.success(`Deleted ${t.name}`);
      await loadTasks();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <Badge variant="outline" className="font-mono text-xs">
          {tasks.filter((t) => t.enabled).length} / {tasks.length} active
        </Badge>
        <Button
          size="sm"
          onClick={() => {
            setName("");
            setIntervalSecs("3600");
            setAction("backup");
            setPayload("");
            setOpenCreate(true);
          }}
        >
          <Plus className="size-3.5 mr-1.5" />
          New Schedule
        </Button>
      </div>

      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-[70px]">On</TableHead>
              <TableHead>Name</TableHead>
              <TableHead className="w-[115px]">Action</TableHead>
              <TableHead className="w-[110px]">Interval</TableHead>
              <TableHead className="w-[220px]">Last Run</TableHead>
              <TableHead className="w-[140px] text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {tasks.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={6}
                  className="h-24 text-center font-mono text-xs text-muted-foreground"
                >
                  No schedules configured
                </TableCell>
              </TableRow>
            ) : (
              tasks.map((t) => (
                <TableRow key={t.id}>
                  <TableCell>
                    <Switch
                      checked={t.enabled}
                      onCheckedChange={(v) => void toggleEnabled(t, v)}
                    />
                  </TableCell>
                  <TableCell>
                    <div className="text-xs font-medium">{t.name}</div>
                    {t.payload && (
                      <div className="font-mono text-[11px] text-muted-foreground truncate max-w-[260px]">
                        {t.payload}
                      </div>
                    )}
                  </TableCell>
                  <TableCell>
                    <Badge variant="secondary" className="font-mono text-[10px]">
                      {t.action}
                    </Badge>
                  </TableCell>
                  <TableCell className="font-mono text-xs">
                    {formatInterval(t.interval_secs)}
                  </TableCell>
                  <TableCell>
                    <div className="font-mono text-[11px] text-muted-foreground">
                      {t.last_run_epoch
                        ? formatEpochDateTime(t.last_run_epoch)
                        : "Never"}
                    </div>
                    {t.last_output && (
                      <div className="font-mono text-[10px] text-muted-foreground truncate max-w-[200px]">
                        {t.last_output}
                      </div>
                    )}
                  </TableCell>
                  <TableCell className="text-right">
                    <div className="inline-flex items-center gap-1">
                      <Button
                        size="xs"
                        variant="outline"
                        disabled={busy}
                        onClick={() => void runNow(t)}
                      >
                        <Play className="size-3 mr-1" />
                        Run
                      </Button>
                      <Button
                        size="icon-xs"
                        variant="ghost"
                        onClick={() => void deleteTask(t)}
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
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>New Schedule</DialogTitle>
          </DialogHeader>
          <form onSubmit={createTask} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="sch-name">Name</Label>
              <Input
                id="sch-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Hourly Snapshot"
                required
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1.5">
                <Label>Action</Label>
                <Select
                  value={action}
                  onValueChange={(v) => {
                    if (v !== null) setAction(v);
                  }}
                >
                  <SelectTrigger className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="backup">CoW Backup</SelectItem>
                    <SelectItem value="command">Console Command</SelectItem>
                    <SelectItem value="hibernate">Hibernate Empty</SelectItem>
                    <SelectItem value="restart">Restart</SelectItem>
                  </SelectContent>
                </Select>
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="sch-int">Interval (s)</Label>
                <Input
                  id="sch-int"
                  type="number"
                  min={10}
                  value={intervalSecs}
                  onChange={(e) => setIntervalSecs(e.target.value)}
                  className="font-mono text-xs"
                />
              </div>
            </div>

            <div className="flex flex-wrap gap-1.5">
              {INTERVAL_PRESETS.map((p) => (
                <Button
                  key={p.secs}
                  type="button"
                  size="xs"
                  variant={Number(intervalSecs) === p.secs ? "default" : "outline"}
                  onClick={() => setIntervalSecs(String(p.secs))}
                >
                  {p.label}
                </Button>
              ))}
            </div>

            {(action === "command" || action === "backup") && (
              <div className="space-y-1.5">
                <Label htmlFor="sch-payload">
                  {action === "command" ? "Command" : "Snapshot Label"}
                </Label>
                <Input
                  id="sch-payload"
                  value={payload}
                  onChange={(e) => setPayload(e.target.value)}
                  placeholder={
                    action === "command" ? "say Auto-save complete" : "auto-hourly"
                  }
                  className="font-mono text-xs"
                />
              </div>
            )}

            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpenCreate(false)}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={busy}>
                Save
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
