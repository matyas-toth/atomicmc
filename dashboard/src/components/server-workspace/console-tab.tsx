"use client";

import * as React from "react";
import {
  Clock,
  Cpu,
  Hash,
  Layers,
  Send,
  Sparkles,
  Sun,
  Moon,
  Users,
} from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  ConsoleLine,
  formatBytes,
  formatEpochTime,
  NodeConnection,
  TenantDetail,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";

interface ConsoleTabProps {
  host: string;
  node: NodeConnection;
  detail: TenantDetail | null;
  onRefresh: () => void;
}

const LEVEL_STYLES: Record<string, string> = {
  INFO: "text-emerald-400",
  CMD: "text-sky-400",
  CHAT: "text-violet-400",
  WARN: "text-amber-400",
};

export function ConsoleTab({ host, node, detail, onRefresh }: ConsoleTabProps) {
  const [logs, setLogs] = React.useState<ConsoleLine[]>([]);
  const [cmd, setCmd] = React.useState("");
  const [history, setHistory] = React.useState<string[]>([]);
  const [histIdx, setHistIdx] = React.useState(-1);
  const [sending, setSending] = React.useState(false);
  const bottomRef = React.useRef<HTMLDivElement | null>(null);

  const fetchLogs = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<{ logs: ConsoleLine[] }>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/logs`
      );
      setLogs(data.logs);
    } catch {
      // silent during transient polls
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void fetchLogs();
    }, 0);
    const id = setInterval(() => {
      void fetchLogs();
    }, 1500);
    return () => {
      clearTimeout(t0);
      clearInterval(id);
    };
  }, [fetchLogs]);

  React.useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [logs.length]);

  const sendCommand = async (raw: string) => {
    const trimmed = raw.trim();
    if (!trimmed) return;
    setSending(true);
    try {
      const { data } = await atomicRequest<{ output: string }>(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/command`,
        { command: trimmed }
      );
      setHistory((prev) => [trimmed, ...prev.filter((c) => c !== trimmed)].slice(0, 50));
      setHistIdx(-1);
      setCmd("");
      if (data.output) {
        toast.success(data.output);
      }
      await fetchLogs();
      onRefresh();
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setSending(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowUp") {
      if (history.length === 0) return;
      e.preventDefault();
      const next = Math.min(histIdx + 1, history.length - 1);
      setHistIdx(next);
      setCmd(history[next] ?? "");
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (histIdx <= 0) {
        setHistIdx(-1);
        setCmd("");
      } else {
        const next = histIdx - 1;
        setHistIdx(next);
        setCmd(history[next] ?? "");
      }
    }
  };

  const s = detail?.summary;

  return (
    <div className="space-y-4">
      {/* Compact Live Resource Strip */}
      <div className="grid grid-cols-2 md:grid-cols-3 lg:grid-cols-6 gap-2.5">
        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>RAM</span>
              <Cpu className="size-3" />
            </div>
            <div className="font-mono text-sm font-semibold">
              {s ? formatBytes(s.est_ram_bytes) : "—"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>Players</span>
              <Users className="size-3" />
            </div>
            <div className="font-mono text-sm font-semibold">
              {s ? `${s.online_players}/${s.max_players}` : "—"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>Deltas</span>
              <Layers className="size-3" />
            </div>
            <div className="font-mono text-sm font-semibold">
              {s ? s.total_mutations.toLocaleString() : "—"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>World Time</span>
              <Clock className="size-3" />
            </div>
            <div className="font-mono text-sm font-semibold">
              {s ? s.time_of_day.toLocaleString() : "—"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>Mobs</span>
              <Sparkles className="size-3" />
            </div>
            <div className="font-mono text-sm font-semibold">
              {detail ? detail.mobs_count : "—"}
            </div>
          </CardContent>
        </Card>

        <Card className="py-2.5">
          <CardContent className="px-3.5 space-y-1">
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span>Seed</span>
              <Hash className="size-3" />
            </div>
            <div className="font-mono text-xs font-semibold truncate">
              {s ? s.seed : "—"}
            </div>
          </CardContent>
        </Card>
      </div>

      {/* Terminal Card */}
      <Card className="py-0 overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 border-b bg-muted/20">
          <div className="flex items-center gap-1.5">
            <Badge variant="outline" className="font-mono text-[10px]">
              {logs.length} lines
            </Badge>
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("time day")}
            >
              <Sun className="size-3 mr-1" />
              Day
            </Button>
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("time night")}
            >
              <Moon className="size-3 mr-1" />
              Night
            </Button>
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("list")}
            >
              List
            </Button>
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("seed")}
            >
              Seed
            </Button>
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("give diamond_block")}
            >
              + Diamond
            </Button>
            <Button
              size="xs"
              variant="outline"
              disabled={sending}
              onClick={() => sendCommand("stats")}
            >
              Stats
            </Button>
          </div>
        </div>

        <ScrollArea className="h-[420px] bg-zinc-950 text-zinc-100 p-3 font-mono text-xs">
          <div className="space-y-1">
            {logs.length === 0 ? (
              <div className="text-zinc-500">
                [--:--:--] [INFO] Server frozen (0 B runtime RAM) · send a command or join to wake
              </div>
            ) : (
              logs.map((line, i) => (
                <div
                  key={`${line.ts}-${i}`}
                  className="leading-relaxed break-all whitespace-pre-wrap"
                >
                  <span className="text-zinc-500 select-none">
                    [{formatEpochTime(line.ts)}]{" "}
                  </span>
                  <span
                    className={`font-semibold select-none ${
                      LEVEL_STYLES[line.level] ?? "text-zinc-400"
                    }`}
                  >
                    [{line.level}]{" "}
                  </span>
                  <span className="text-zinc-200">{line.text}</span>
                </div>
              ))
            )}
            <div ref={bottomRef} />
          </div>
        </ScrollArea>

        <form
          className="flex items-center gap-2 p-2.5 border-t bg-card"
          onSubmit={(e) => {
            e.preventDefault();
            void sendCommand(cmd);
          }}
        >
          <span className="font-mono text-xs text-muted-foreground pl-1 select-none">
            &gt;
          </span>
          <Input
            value={cmd}
            onChange={(e) => setCmd(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Command (time day, say hello, kick <user>, seed, stats)..."
            className="h-8 font-mono text-xs border-0 shadow-none focus-visible:ring-0 bg-transparent"
          />
          <Button size="sm" type="submit" disabled={sending || !cmd.trim()}>
            <Send className="size-3.5 mr-1.5" />
            Send
          </Button>
        </form>
      </Card>
    </div>
  );
}
