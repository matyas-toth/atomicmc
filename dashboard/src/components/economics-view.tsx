"use client";

import * as React from "react";
import {
  Area,
  AreaChart,
  CartesianGrid,
  Line,
  LineChart,
  ReferenceLine,
  XAxis,
  YAxis,
} from "recharts";
import {
  ATOMIC_ACTIVE_WORLDS_PER_CORE,
  DENSITY_SCALING_DATA,
  ENGINE_COMPARISON,
  PAPER_RAM_GB_PER_SERVER,
} from "@/lib/benchmarks";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  ChartConfig,
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import { Label } from "@/components/ui/label";
import { Slider } from "@/components/ui/slider";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

const ramChartConfig = {
  ramMb: {
    label: "RAM (MB)",
    color: "var(--chart-1)",
  },
} satisfies ChartConfig;

const msptChartConfig = {
  mspt: {
    label: "MSPT (ms)",
    color: "var(--chart-2)",
  },
} satisfies ChartConfig;

export function EconomicsView() {
  const [cores, setCores] = React.useState(16);
  const [ramGb, setRamGb] = React.useState(64);
  const [nodeCost, setNodeCost] = React.useState(65);
  const [retailPrice, setRetailPrice] = React.useState(4);

  const usableRamGb = ramGb * 0.8;
  const paperMaxServers = Math.max(
    1,
    Math.floor(usableRamGb / PAPER_RAM_GB_PER_SERVER)
  );
  const atomicMaxActive = Math.floor(cores * ATOMIC_ACTIVE_WORLDS_PER_CORE);
  // Dormant worlds at 44 B RAM + 88 B disk (conservative 10% RAM budget for index)
  const atomicMaxDormant = Math.min(
    25_000_000,
    Math.floor((usableRamGb * 0.1 * 1024 * 1024 * 1024) / 44)
  );

  const paperCostPerSrv = nodeCost / paperMaxServers;
  const atomicCostPerActive = nodeCost / atomicMaxActive;
  const paperMaxRevenue = paperMaxServers * retailPrice;
  const atomicRevenue10k = Math.min(atomicMaxActive, 10_000) * retailPrice;
  const densityMultiplier = Math.round(atomicMaxActive / paperMaxServers);

  return (
    <div className="space-y-4">
      {/* Interactive Bare-Metal Controls */}
      <Card className="py-4">
        <CardContent className="px-4 grid grid-cols-1 md:grid-cols-4 gap-5">
          <div className="space-y-2.5">
            <div className="flex items-center justify-between text-xs">
              <Label>CPU Cores</Label>
              <span className="font-mono font-semibold">{cores} vCPU</span>
            </div>
            <Slider
              value={[cores]}
              min={4}
              max={64}
              step={2}
              onValueChange={(v) => {
                const n = Array.isArray(v) ? v[0] : v;
                if (typeof n === "number") setCores(n);
              }}
            />
          </div>

          <div className="space-y-2.5">
            <div className="flex items-center justify-between text-xs">
              <Label>Host RAM</Label>
              <span className="font-mono font-semibold">{ramGb} GB</span>
            </div>
            <Slider
              value={[ramGb]}
              min={16}
              max={256}
              step={16}
              onValueChange={(v) => {
                const n = Array.isArray(v) ? v[0] : v;
                if (typeof n === "number") setRamGb(n);
              }}
            />
          </div>

          <div className="space-y-2.5">
            <div className="flex items-center justify-between text-xs">
              <Label>Bare-Metal Cost</Label>
              <span className="font-mono font-semibold">${nodeCost}/mo</span>
            </div>
            <Slider
              value={[nodeCost]}
              min={20}
              max={400}
              step={5}
              onValueChange={(v) => {
                const n = Array.isArray(v) ? v[0] : v;
                if (typeof n === "number") setNodeCost(n);
              }}
            />
          </div>

          <div className="space-y-2.5">
            <div className="flex items-center justify-between text-xs">
              <Label>Plan Price</Label>
              <span className="font-mono font-semibold">${retailPrice}/mo</span>
            </div>
            <Slider
              value={[retailPrice]}
              min={1}
              max={20}
              step={1}
              onValueChange={(v) => {
                const n = Array.isArray(v) ? v[0] : v;
                if (typeof n === "number") setRetailPrice(n);
              }}
            />
          </div>
        </CardContent>
      </Card>

      {/* Side-by-Side Unit Economics */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
        <Card className="py-4">
          <CardHeader className="px-4 pb-2 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm">PaperMC 1.21.8</CardTitle>
            <Badge variant="destructive">Conventional</Badge>
          </CardHeader>
          <CardContent className="px-4 grid grid-cols-2 gap-3 pt-2">
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">Max Servers</div>
              <div className="font-mono text-xl font-semibold mt-0.5">
                {paperMaxServers.toLocaleString()}
              </div>
            </div>
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">Infra / Server</div>
              <div className="font-mono text-xl font-semibold mt-0.5">
                ${paperCostPerSrv.toFixed(2)}/mo
              </div>
            </div>
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">Cold-Start</div>
              <div className="font-mono text-xl font-semibold mt-0.5">16.5 s</div>
            </div>
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">Max Node Gross</div>
              <div className="font-mono text-xl font-semibold mt-0.5">
                ${paperMaxRevenue.toLocaleString()}/mo
              </div>
            </div>
          </CardContent>
        </Card>

        <Card className="py-4 border-emerald-500/30">
          <CardHeader className="px-4 pb-2 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm">AtomicMC Hypervisor</CardTitle>
            <Badge className="bg-emerald-500/15 text-emerald-400 border-emerald-500/30 font-mono">
              {densityMultiplier.toLocaleString()}× denser
            </Badge>
          </CardHeader>
          <CardContent className="px-4 grid grid-cols-2 gap-3 pt-2">
            <div className="rounded-lg border bg-emerald-500/5 border-emerald-500/20 p-3">
              <div className="text-[11px] text-muted-foreground">Active @ 20 TPS</div>
              <div className="font-mono text-xl font-semibold text-emerald-400 mt-0.5">
                {atomicMaxActive.toLocaleString()}
              </div>
            </div>
            <div className="rounded-lg border bg-emerald-500/5 border-emerald-500/20 p-3">
              <div className="text-[11px] text-muted-foreground">Infra / Active</div>
              <div className="font-mono text-xl font-semibold text-emerald-400 mt-0.5">
                ${atomicCostPerActive.toFixed(4)}/mo
              </div>
            </div>
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">Dormant Capacity</div>
              <div className="font-mono text-xl font-semibold mt-0.5">
                {(atomicMaxDormant / 1_000_000).toFixed(1)}M
              </div>
            </div>
            <div className="rounded-lg border bg-muted/20 p-3">
              <div className="text-[11px] text-muted-foreground">At 10k Active</div>
              <div className="font-mono text-xl font-semibold mt-0.5">
                ${atomicRevenue10k.toLocaleString()}/mo
              </div>
            </div>
          </CardContent>
        </Card>
      </div>

      {/* Measured Scaling Charts */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <Card className="py-4">
          <CardHeader className="px-4 pb-2 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm">RAM vs Active Worlds</CardTitle>
            <Badge variant="outline" className="font-mono text-[10px]">
              15.9 KB / world
            </Badge>
          </CardHeader>
          <CardContent className="px-4 pt-2">
            <ChartContainer config={ramChartConfig} className="h-[210px] w-full">
              <AreaChart data={DENSITY_SCALING_DATA}>
                <CartesianGrid vertical={false} strokeDasharray="3 3" />
                <XAxis
                  dataKey="label"
                  tickLine={false}
                  axisLine={false}
                  fontSize={11}
                />
                <YAxis
                  tickLine={false}
                  axisLine={false}
                  fontSize={11}
                  width={42}
                  tickFormatter={(v) => `${v}M`}
                />
                <ChartTooltip content={<ChartTooltipContent />} />
                <Area
                  type="monotone"
                  dataKey="ramMb"
                  stroke="var(--color-ramMb)"
                  fill="var(--color-ramMb)"
                  fillOpacity={0.18}
                  strokeWidth={2}
                />
              </AreaChart>
            </ChartContainer>
          </CardContent>
        </Card>

        <Card className="py-4">
          <CardHeader className="px-4 pb-2 flex-row items-center justify-between space-y-0">
            <CardTitle className="text-sm">MSPT vs 20 TPS Budget</CardTitle>
            <Badge variant="outline" className="font-mono text-[10px]">
              20.00 TPS @ 15.8k
            </Badge>
          </CardHeader>
          <CardContent className="px-4 pt-2">
            <ChartContainer config={msptChartConfig} className="h-[210px] w-full">
              <LineChart data={DENSITY_SCALING_DATA}>
                <CartesianGrid vertical={false} strokeDasharray="3 3" />
                <XAxis
                  dataKey="label"
                  tickLine={false}
                  axisLine={false}
                  fontSize={11}
                />
                <YAxis
                  domain={[0, 55]}
                  tickLine={false}
                  axisLine={false}
                  fontSize={11}
                  width={42}
                  tickFormatter={(v) => `${v}ms`}
                />
                <ChartTooltip content={<ChartTooltipContent />} />
                <ReferenceLine
                  y={50}
                  stroke="#f59e0b"
                  strokeDasharray="4 4"
                />
                <Line
                  type="monotone"
                  dataKey="mspt"
                  stroke="var(--color-mspt)"
                  strokeWidth={2}
                  dot={{ r: 3 }}
                />
              </LineChart>
            </ChartContainer>
          </CardContent>
        </Card>
      </div>

      {/* Measured Baseline Table */}
      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Metric</TableHead>
              <TableHead>PaperMC 1.21.8</TableHead>
              <TableHead>AtomicMC</TableHead>
              <TableHead className="text-right">Delta</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {ENGINE_COMPARISON.map((row) => (
              <TableRow key={row.metric}>
                <TableCell className="text-xs font-medium">{row.metric}</TableCell>
                <TableCell className="font-mono text-xs text-muted-foreground">
                  {row.paper}
                </TableCell>
                <TableCell className="font-mono text-xs font-semibold">
                  {row.atomic}
                </TableCell>
                <TableCell className="text-right">
                  <Badge
                    variant="secondary"
                    className="font-mono text-[10px] text-emerald-400"
                  >
                    {row.factor}
                  </Badge>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>
    </div>
  );
}
