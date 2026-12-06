"use client";

import * as React from "react";
import { RefreshCw } from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  AuditEvent,
  formatEpochDateTime,
  NodeConnection,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface ActivityTabProps {
  host: string;
  node: NodeConnection;
}

export function ActivityTab({ host, node }: ActivityTabProps) {
  const [events, setEvents] = React.useState<AuditEvent[]>([]);
  const [loading, setLoading] = React.useState(false);

  const loadAudit = React.useCallback(async () => {
    setLoading(true);
    try {
      const { data } = await atomicRequest<{ events: AuditEvent[] }>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/audit?limit=100`
      );
      setEvents(data.events);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setLoading(false);
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadAudit();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadAudit]);

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <Badge variant="outline" className="font-mono text-xs">
          {events.length} events
        </Badge>
        <Button
          size="sm"
          variant="outline"
          disabled={loading}
          onClick={() => void loadAudit()}
        >
          <RefreshCw className={`size-3.5 mr-1.5 ${loading ? "animate-spin" : ""}`} />
          Refresh
        </Button>
      </div>

      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-[175px]">Event</TableHead>
              <TableHead>Detail</TableHead>
              <TableHead className="w-[170px] text-right">Time</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {events.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={3}
                  className="h-24 text-center font-mono text-xs text-muted-foreground"
                >
                  No audit events yet
                </TableCell>
              </TableRow>
            ) : (
              events.map((ev, idx) => (
                <TableRow key={`${ev.ts}-${idx}`}>
                  <TableCell>
                    <Badge variant="secondary" className="font-mono text-[10px]">
                      {ev.event}
                    </Badge>
                  </TableCell>
                  <TableCell className="font-mono text-xs truncate max-w-[460px]">
                    {ev.detail}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground text-right">
                    {formatEpochDateTime(ev.ts)}
                  </TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </Card>
    </div>
  );
}
