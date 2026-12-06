"use client";

import * as React from "react";
import { RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { atomicRequest, NodeConnection, TenantDetail } from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

interface SettingsTabProps {
  host: string;
  node: NodeConnection;
  detail: TenantDetail | null;
  onRefresh: () => void;
  onDeleted: () => void;
}

export function SettingsTab({
  host,
  node,
  detail,
  onRefresh,
  onDeleted,
}: SettingsTabProps) {
  const [newSeed, setNewSeed] = React.useState("");
  const [confirmHost, setConfirmHost] = React.useState("");
  const [busy, setBusy] = React.useState(false);

  const resetWorld = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/reset`,
        newSeed.trim() ? { seed: newSeed.trim() } : {}
      );
      toast.success("World reset");
      setNewSeed("");
      onRefresh();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  const deleteServer = async (e: React.FormEvent) => {
    e.preventDefault();
    if (confirmHost.trim() !== host) {
      toast.error(`Type ${host} to confirm`);
      return;
    }
    setBusy(true);
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(host)}`
      );
      toast.success(`Deleted ${host}`);
      onDeleted();
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
      <Card className="py-4">
        <CardHeader className="px-4 pb-3">
          <CardTitle className="text-sm">World Reset</CardTitle>
        </CardHeader>
        <CardContent className="px-4">
          <form onSubmit={resetWorld} className="space-y-4">
            <div className="space-y-1.5">
              <Label>Current Seed</Label>
              <Input
                value={detail?.summary.seed ?? "—"}
                readOnly
                className="font-mono text-xs bg-muted/40"
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="reset-seed">New Seed (optional)</Label>
              <Input
                id="reset-seed"
                value={newSeed}
                onChange={(e) => setNewSeed(e.target.value)}
                placeholder="Keep existing or enter new seed"
                className="font-mono text-xs"
              />
            </div>
            <Button type="submit" variant="outline" disabled={busy}>
              <RotateCcw className="size-3.5 mr-1.5" />
              Wipe Deltas &amp; Reset World
            </Button>
          </form>
        </CardContent>
      </Card>

      <Card className="py-4 border-destructive/40">
        <CardHeader className="px-4 pb-3">
          <CardTitle className="text-sm text-destructive">Delete Server</CardTitle>
        </CardHeader>
        <CardContent className="px-4">
          <form onSubmit={deleteServer} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="del-confirm">Confirm Host</Label>
              <Input
                id="del-confirm"
                value={confirmHost}
                onChange={(e) => setConfirmHost(e.target.value)}
                placeholder={host}
                className="font-mono text-xs"
              />
            </div>
            <Button
              type="submit"
              variant="destructive"
              disabled={busy || confirmHost.trim() !== host}
            >
              <Trash2 className="size-3.5 mr-1.5" />
              Delete Permanently
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  );
}
