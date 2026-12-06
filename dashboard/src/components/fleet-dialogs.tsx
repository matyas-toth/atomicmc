"use client";

import * as React from "react";
import { toast } from "sonner";
import { atomicRequest, NodeConnection } from "@/lib/api";
import { Button } from "@/components/ui/button";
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

export function NewServerDialog({
  open,
  onOpenChange,
  node,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  node: NodeConnection;
  onCreated: () => void;
}) {
  const [host, setHost] = React.useState("");
  const [motd, setMotd] = React.useState("");
  const [seed, setSeed] = React.useState("");
  const [gamemode, setGamemode] = React.useState("1");
  const [maxPlayers, setMaxPlayers] = React.useState("20");
  const [wakeNow, setWakeNow] = React.useState(true);
  const [busy, setBusy] = React.useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!host.trim()) return;
    setBusy(true);
    try {
      await atomicRequest(node, "POST", "/api/v1/tenants", {
        host: host.trim(),
        motd: motd.trim() || undefined,
        seed: seed.trim() || undefined,
        gamemode: Number(gamemode),
        max_players: Number(maxPlayers) || 20,
        wake_now: wakeNow,
      });
      toast.success(`Created ${host.trim()}`);
      setHost("");
      setMotd("");
      setSeed("");
      onCreated();
      onOpenChange(false);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>New Server</DialogTitle>
        </DialogHeader>
        <form onSubmit={submit} className="space-y-3">
          <div className="space-y-1.5">
            <Label htmlFor="ns-host">SNI Hostname</Label>
            <Input
              id="ns-host"
              required
              placeholder="smp-01.mycraft.gg"
              value={host}
              onChange={(e) => setHost(e.target.value)}
              className="font-mono"
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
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
            <div className="space-y-1.5">
              <Label htmlFor="ns-max">Max Players</Label>
              <Input
                id="ns-max"
                type="number"
                min={1}
                max={500}
                value={maxPlayers}
                onChange={(e) => setMaxPlayers(e.target.value)}
              />
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <Label htmlFor="ns-seed">Seed</Label>
              <Input
                id="ns-seed"
                placeholder="Auto"
                value={seed}
                onChange={(e) => setSeed(e.target.value)}
                className="font-mono"
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="ns-motd">MOTD</Label>
              <Input
                id="ns-motd"
                placeholder="Default"
                value={motd}
                onChange={(e) => setMotd(e.target.value)}
              />
            </div>
          </div>
          <div className="flex items-center justify-between pt-1">
            <Label htmlFor="ns-wake">Wake immediately</Label>
            <Switch
              id="ns-wake"
              checked={wakeNow}
              onCheckedChange={setWakeNow}
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button type="submit" disabled={busy || !host.trim()}>
              Deploy
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function BulkProvisionDialog({
  open,
  onOpenChange,
  node,
  onProvisioned,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  node: NodeConnection;
  onProvisioned: () => void;
}) {
  const [prefix, setPrefix] = React.useState("realm-");
  const [count, setCount] = React.useState("1000");
  const [sharedSeed, setSharedSeed] = React.useState("");
  const [gamemode, setGamemode] = React.useState("1");
  const [maxPlayers, setMaxPlayers] = React.useState("20");
  const [busy, setBusy] = React.useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const { data } = await atomicRequest<{
        provisioned: number;
        elapsed_ms: number;
      }>(node, "POST", "/api/v1/fleet/provision", {
        prefix: prefix.trim() || "srv-",
        count: Math.max(1, Number(count) || 100),
        shared_seed: sharedSeed.trim() || undefined,
        gamemode: Number(gamemode),
        max_players: Number(maxPlayers) || 20,
      });
      toast.success(
        `Provisioned ${data.provisioned.toLocaleString()} worlds in ${data.elapsed_ms} ms`
      );
      onProvisioned();
      onOpenChange(false);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Bulk Provision Fleet</DialogTitle>
        </DialogHeader>
        <form onSubmit={submit} className="space-y-3">
          <div className="flex gap-1.5">
            {["100", "1000", "10000", "100000"].map((preset) => (
              <Button
                key={preset}
                type="button"
                size="xs"
                variant={count === preset ? "default" : "outline"}
                onClick={() => setCount(preset)}
                className="flex-1 font-mono"
              >
                {Number(preset).toLocaleString()}
              </Button>
            ))}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <Label htmlFor="bp-prefix">Host Prefix</Label>
              <Input
                id="bp-prefix"
                value={prefix}
                onChange={(e) => setPrefix(e.target.value)}
                className="font-mono"
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="bp-count">Worlds</Label>
              <Input
                id="bp-count"
                type="number"
                min={1}
                max={250000}
                value={count}
                onChange={(e) => setCount(e.target.value)}
                className="font-mono"
              />
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <Label htmlFor="bp-seed">Template Seed</Label>
              <Input
                id="bp-seed"
                placeholder="Unique per world"
                value={sharedSeed}
                onChange={(e) => setSharedSeed(e.target.value)}
                className="font-mono"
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
                </SelectContent>
              </Select>
            </div>
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="bp-mp">Max Players / World</Label>
            <Input
              id="bp-mp"
              type="number"
              min={1}
              max={500}
              value={maxPlayers}
              onChange={(e) => setMaxPlayers(e.target.value)}
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              Provision
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function LoadTestDialog({
  open,
  onOpenChange,
  node,
  onStarted,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  node: NodeConnection;
  onStarted: () => void;
}) {
  const [tenants, setTenants] = React.useState("50");
  const [ppt, setPpt] = React.useState("1");
  const [holdSecs, setHoldSecs] = React.useState("12");
  const [prefix, setPrefix] = React.useState("live-");
  const [busy, setBusy] = React.useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const { data } = await atomicRequest<{
        tenants: number;
        players_per_tenant: number;
        hold_secs: number;
      }>(node, "POST", "/api/v1/fleet/load-test", {
        tenants: Number(tenants) || 25,
        players_per_tenant: Number(ppt) || 1,
        hold_secs: Number(holdSecs) || 10,
        prefix: prefix.trim() || "live-",
      });
      toast.success(
        `Spawning ${data.tenants * data.players_per_tenant} bots across ${data.tenants} worlds (${data.hold_secs}s)`
      );
      onStarted();
      onOpenChange(false);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>Live Bot Swarm</DialogTitle>
        </DialogHeader>
        <form onSubmit={submit} className="space-y-3">
          <div className="flex gap-1.5">
            {["10", "50", "200", "500"].map((p) => (
              <Button
                key={p}
                type="button"
                size="xs"
                variant={tenants === p ? "default" : "outline"}
                onClick={() => setTenants(p)}
                className="flex-1 font-mono"
              >
                {p}
              </Button>
            ))}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <Label htmlFor="lt-t">Worlds</Label>
              <Input
                id="lt-t"
                type="number"
                min={1}
                max={500}
                value={tenants}
                onChange={(e) => setTenants(e.target.value)}
                className="font-mono"
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="lt-p">Players / World</Label>
              <Input
                id="lt-p"
                type="number"
                min={1}
                max={10}
                value={ppt}
                onChange={(e) => setPpt(e.target.value)}
                className="font-mono"
              />
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="space-y-1.5">
              <Label htmlFor="lt-s">Duration (s)</Label>
              <Input
                id="lt-s"
                type="number"
                min={2}
                max={30}
                value={holdSecs}
                onChange={(e) => setHoldSecs(e.target.value)}
                className="font-mono"
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="lt-pref">Prefix</Label>
              <Input
                id="lt-pref"
                value={prefix}
                onChange={(e) => setPrefix(e.target.value)}
                className="font-mono"
              />
            </div>
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              Launch Bots
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function NodeSettingsDialog({
  open,
  onOpenChange,
  node,
  onSave,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  node: NodeConnection;
  onSave: (next: NodeConnection) => void;
}) {
  const [baseUrl, setBaseUrl] = React.useState(node.baseUrl);
  const [apiKey, setApiKey] = React.useState(node.apiKey);

  const handleOpenChange = (nextOpen: boolean) => {
    if (nextOpen) {
      setBaseUrl(node.baseUrl);
      setApiKey(node.apiKey);
    }
    onOpenChange(nextOpen);
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Node Connection</DialogTitle>
        </DialogHeader>
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            onSave({ baseUrl: baseUrl.trim(), apiKey: apiKey.trim() });
            toast.success("Node updated");
            onOpenChange(false);
          }}
        >
          <div className="space-y-1.5">
            <Label htmlFor="nc-url">Control Plane URL</Label>
            <Input
              id="nc-url"
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              placeholder="http://127.0.0.1:25580"
              className="font-mono"
            />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="nc-key">Bearer API Key</Label>
            <Input
              id="nc-key"
              type="password"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder="Optional"
              className="font-mono"
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button type="submit">Connect</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
