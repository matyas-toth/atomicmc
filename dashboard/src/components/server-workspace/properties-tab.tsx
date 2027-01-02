"use client";

import * as React from "react";
import { Save } from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  DIFFICULTY_LABELS,
  GAMEMODE_LABELS,
  NodeConnection,
  TenantSettings,
  TenantSettingsResponse,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";

interface PropertiesTabProps {
  host: string;
  node: NodeConnection;
  onRefresh: () => void;
}

const DEFAULT_SETTINGS: TenantSettings = {
  difficulty: 2,
  pvp: true,
  hunger: true,
  hardcore: false,
  allow_flight: false,
  whitelist_enabled: false,
  spawn_protection: 0,
  view_distance: 4,
  hibernate_after_secs: 2,
  ambient_mobs: true,
  online_mode: false,
  enable_command_block: true,
  spawn_monsters: true,
  spawn_animals: true,
  allow_nether: false,
};

export function PropertiesTab({ host, node, onRefresh }: PropertiesTabProps) {
  const [motd, setMotd] = React.useState("");
  const [maxPlayers, setMaxPlayers] = React.useState("20");
  const [gamemode, setGamemode] = React.useState("1");
  const [settings, setSettings] = React.useState<TenantSettings>(DEFAULT_SETTINGS);
  const [saving, setSaving] = React.useState(false);

  const loadSettings = React.useCallback(async () => {
    try {
      const { data } = await atomicRequest<TenantSettingsResponse>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(host)}/settings`
      );
      setMotd(data.motd);
      setMaxPlayers(String(data.max_players));
      setGamemode(String(data.gamemode));
      setSettings(data.settings);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  }, [host, node]);

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadSettings();
    }, 0);
    return () => clearTimeout(t0);
  }, [loadSettings]);

  const setBool = (key: keyof TenantSettings, val: boolean) => {
    setSettings((prev) => ({ ...prev, [key]: val }));
  };

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await atomicRequest(
        node,
        "PUT",
        `/api/v1/tenants/${encodeURIComponent(host)}/settings`,
        {
          motd,
          max_players: Math.max(1, Math.min(10000, Number(maxPlayers) || 20)),
          gamemode: Number(gamemode),
          settings,
        }
      );
      toast.success("Synced server.properties");
      onRefresh();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setSaving(false);
    }
  };

  const toggleRows: { key: keyof TenantSettings; label: string }[] = [
    { key: "pvp", label: "PvP" },
    { key: "hunger", label: "Hunger" },
    { key: "hardcore", label: "Hardcore" },
    { key: "allow_flight", label: "Allow Flight" },
    { key: "whitelist_enabled", label: "Whitelist" },
    { key: "enable_command_block", label: "Command Blocks" },
    { key: "spawn_monsters", label: "Spawn Monsters" },
    { key: "spawn_animals", label: "Spawn Animals" },
    { key: "ambient_mobs", label: "Ambient Mobs" },
    { key: "allow_nether", label: "Allow Nether" },
    { key: "online_mode", label: "Online Mode" },
  ];

  return (
    <form onSubmit={save} className="space-y-4">
      <div className="flex items-center justify-between">
        <Badge variant="outline" className="font-mono text-xs">
          server.properties
        </Badge>
        <Button size="sm" type="submit" disabled={saving}>
          <Save className="size-3.5 mr-1.5" />
          Save Properties
        </Button>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <Card className="py-4">
          <CardHeader className="px-4 pb-3">
            <CardTitle className="text-sm">Core &amp; Startup</CardTitle>
          </CardHeader>
          <CardContent className="px-4 space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="prop-motd">MOTD</Label>
              <Input
                id="prop-motd"
                value={motd}
                onChange={(e) => setMotd(e.target.value)}
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1.5">
                <Label>Gamemode</Label>
                <Select
                  value={gamemode}
                  onValueChange={(v) => {
                    if (v !== null) setGamemode(v);
                  }}
                >
                  <SelectTrigger className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {Object.entries(GAMEMODE_LABELS).map(([k, label]) => (
                      <SelectItem key={k} value={k}>
                        {label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <div className="space-y-1.5">
                <Label>Difficulty</Label>
                <Select
                  value={String(settings.difficulty)}
                  onValueChange={(v) => {
                    if (v !== null) {
                      setSettings((prev) => ({
                        ...prev,
                        difficulty: Number(v),
                      }));
                    }
                  }}
                >
                  <SelectTrigger className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {Object.entries(DIFFICULTY_LABELS).map(([k, label]) => (
                      <SelectItem key={k} value={k}>
                        {label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div className="grid grid-cols-3 gap-3">
              <div className="space-y-1.5">
                <Label htmlFor="prop-max">Max Players</Label>
                <Input
                  id="prop-max"
                  type="number"
                  min={1}
                  max={10000}
                  value={maxPlayers}
                  onChange={(e) => setMaxPlayers(e.target.value)}
                  className="font-mono text-xs"
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="prop-spawn">Spawn Protect</Label>
                <Input
                  id="prop-spawn"
                  type="number"
                  min={0}
                  max={256}
                  value={settings.spawn_protection}
                  onChange={(e) =>
                    setSettings((prev) => ({
                      ...prev,
                      spawn_protection: Math.max(0, Number(e.target.value) || 0),
                    }))
                  }
                  className="font-mono text-xs"
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="prop-hib">Hibernate (s)</Label>
                <Input
                  id="prop-hib"
                  type="number"
                  min={1}
                  max={3600}
                  value={settings.hibernate_after_secs}
                  onChange={(e) =>
                    setSettings((prev) => ({
                      ...prev,
                      hibernate_after_secs: Math.max(
                        1,
                        Number(e.target.value) || 2
                      ),
                    }))
                  }
                  className="font-mono text-xs"
                />
              </div>
            </div>

            <div className="space-y-2 pt-1">
              <div className="flex items-center justify-between">
                <Label>View Distance</Label>
                <Badge variant="secondary" className="font-mono text-xs">
                  {settings.view_distance} chunks
                </Badge>
              </div>
              <Slider
                value={[settings.view_distance]}
                min={2}
                max={12}
                step={1}
                onValueChange={(v) => {
                  const n = Array.isArray(v) ? v[0] : v;
                  if (typeof n === "number") {
                    setSettings((prev) => ({ ...prev, view_distance: n }));
                  }
                }}
              />
            </div>
          </CardContent>
        </Card>

        <Card className="py-4">
          <CardHeader className="px-4 pb-3">
            <CardTitle className="text-sm">Gameplay &amp; Rules</CardTitle>
          </CardHeader>
          <CardContent className="px-4">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              {toggleRows.map((row) => (
                <div
                  key={row.key}
                  className="flex items-center justify-between rounded-lg border px-3 py-2.5"
                >
                  <Label htmlFor={`sw-${row.key}`} className="text-xs">
                    {row.label}
                  </Label>
                  <Switch
                    id={`sw-${row.key}`}
                    checked={Boolean(settings[row.key])}
                    onCheckedChange={(v) => setBool(row.key, v)}
                  />
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
      </div>
    </form>
  );
}
