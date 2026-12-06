"use client";

import * as React from "react";
import { Copy, Play } from "lucide-react";
import { toast } from "sonner";
import { atomicRequest, NodeConnection } from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface EndpointSpec {
  id: string;
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  hasHostParam?: boolean;
  defaultBody?: string;
}

const ENDPOINTS: EndpointSpec[] = [
  { id: "metrics", method: "GET", path: "/api/v1/metrics" },
  {
    id: "list",
    method: "GET",
    path: "/api/v1/tenants?state=all&limit=25&offset=0",
  },
  {
    id: "create",
    method: "POST",
    path: "/api/v1/tenants",
    defaultBody: JSON.stringify(
      {
        host: "customer-01.host.gg",
        motd: "Customer SMP",
        gamemode: 0,
        max_players: 20,
        wake_now: true,
      },
      null,
      2
    ),
  },
  {
    id: "detail",
    method: "GET",
    path: "/api/v1/tenants/{host}",
    hasHostParam: true,
  },
  {
    id: "wake",
    method: "POST",
    path: "/api/v1/tenants/{host}/wake",
    hasHostParam: true,
  },
  {
    id: "restart",
    method: "POST",
    path: "/api/v1/tenants/{host}/restart",
    hasHostParam: true,
  },
  {
    id: "hibernate",
    method: "POST",
    path: "/api/v1/tenants/{host}/hibernate",
    hasHostParam: true,
    defaultBody: JSON.stringify({ force: true }, null, 2),
  },
  {
    id: "command",
    method: "POST",
    path: "/api/v1/tenants/{host}/command",
    hasHostParam: true,
    defaultBody: JSON.stringify({ command: "time day" }, null, 2),
  },
  {
    id: "logs",
    method: "GET",
    path: "/api/v1/tenants/{host}/logs",
    hasHostParam: true,
  },
  {
    id: "files-list",
    method: "GET",
    path: "/api/v1/tenants/{host}/files?path=",
    hasHostParam: true,
  },
  {
    id: "files-read",
    method: "GET",
    path: "/api/v1/tenants/{host}/files/read?path=server.properties",
    hasHostParam: true,
  },
  {
    id: "files-write",
    method: "PUT",
    path: "/api/v1/tenants/{host}/files/write",
    hasHostParam: true,
    defaultBody: JSON.stringify(
      { path: "eula.txt", content: "eula=true\n" },
      null,
      2
    ),
  },
  {
    id: "files-mkdir",
    method: "POST",
    path: "/api/v1/tenants/{host}/files/mkdir",
    hasHostParam: true,
    defaultBody: JSON.stringify({ path: "plugins/myplugin" }, null, 2),
  },
  {
    id: "settings-get",
    method: "GET",
    path: "/api/v1/tenants/{host}/settings",
    hasHostParam: true,
  },
  {
    id: "access-get",
    method: "GET",
    path: "/api/v1/tenants/{host}/access",
    hasHostParam: true,
  },
  {
    id: "backups-list",
    method: "GET",
    path: "/api/v1/tenants/{host}/backups",
    hasHostParam: true,
  },
  {
    id: "backups-create",
    method: "POST",
    path: "/api/v1/tenants/{host}/backups",
    hasHostParam: true,
    defaultBody: JSON.stringify({ name: "pre-deploy" }, null, 2),
  },
  {
    id: "schedules-list",
    method: "GET",
    path: "/api/v1/tenants/{host}/schedules",
    hasHostParam: true,
  },
  {
    id: "aliases-list",
    method: "GET",
    path: "/api/v1/tenants/{host}/aliases",
    hasHostParam: true,
  },
  {
    id: "aliases-add",
    method: "POST",
    path: "/api/v1/tenants/{host}/aliases",
    hasHostParam: true,
    defaultBody: JSON.stringify({ alias: "play.custom.gg" }, null, 2),
  },
  {
    id: "audit-list",
    method: "GET",
    path: "/api/v1/tenants/{host}/audit?limit=50",
    hasHostParam: true,
  },
  {
    id: "reset",
    method: "POST",
    path: "/api/v1/tenants/{host}/reset",
    hasHostParam: true,
    defaultBody: JSON.stringify({ seed: "123456789" }, null, 2),
  },
  {
    id: "patch",
    method: "PATCH",
    path: "/api/v1/tenants/{host}",
    hasHostParam: true,
    defaultBody: JSON.stringify(
      { motd: "Updated MOTD", max_players: 40, gamemode: 1 },
      null,
      2
    ),
  },
  {
    id: "delete",
    method: "DELETE",
    path: "/api/v1/tenants/{host}",
    hasHostParam: true,
  },
  {
    id: "provision",
    method: "POST",
    path: "/api/v1/fleet/provision",
    defaultBody: JSON.stringify(
      { prefix: "tenant-", count: 1000, gamemode: 1, max_players: 20 },
      null,
      2
    ),
  },
  {
    id: "hiball",
    method: "POST",
    path: "/api/v1/fleet/hibernate-all",
    defaultBody: JSON.stringify({ force: true }, null, 2),
  },
];

const METHOD_COLORS: Record<EndpointSpec["method"], string> = {
  GET: "bg-sky-500/15 text-sky-400 border-sky-500/30",
  POST: "bg-emerald-500/15 text-emerald-400 border-emerald-500/30",
  PUT: "bg-violet-500/15 text-violet-400 border-violet-500/30",
  PATCH: "bg-amber-500/15 text-amber-400 border-amber-500/30",
  DELETE: "bg-red-500/15 text-red-400 border-red-500/30",
};

export function ApiConsoleView({ node }: { node: NodeConnection }) {
  const [selectedId, setSelectedId] = React.useState(ENDPOINTS[0].id);
  const [hostParam, setHostParam] = React.useState("customer-01.host.gg");
  const [bodyText, setBodyText] = React.useState(ENDPOINTS[0].defaultBody ?? "");
  const [response, setResponse] = React.useState<{
    status: number;
    elapsedMs: number;
    body: string;
  } | null>(null);
  const [busy, setBusy] = React.useState(false);

  const spec = ENDPOINTS.find((e) => e.id === selectedId) ?? ENDPOINTS[0];

  const selectEndpoint = (ep: EndpointSpec) => {
    setSelectedId(ep.id);
    setBodyText(ep.defaultBody ?? "");
    setResponse(null);
  };

  const resolvedPath = spec.hasHostParam
    ? spec.path.replace("{host}", encodeURIComponent(hostParam.trim() || "demo"))
    : spec.path;
  const fullUrl = `${node.baseUrl.replace(/\/+$/, "")}${resolvedPath}`;

  const send = async () => {
    setBusy(true);
    try {
      const parsedBody =
        bodyText.trim() && spec.method !== "GET" && spec.method !== "DELETE"
          ? JSON.parse(bodyText)
          : undefined;
      const res = await atomicRequest<unknown>(
        node,
        spec.method,
        resolvedPath,
        parsedBody
      );
      setResponse({
        status: res.status,
        elapsedMs: res.elapsedMs,
        body: JSON.stringify(res.data, null, 2),
      });
    } catch (e) {
      setResponse({
        status: 0,
        elapsedMs: 0,
        body: JSON.stringify(
          { error: e instanceof Error ? e.message : String(e) },
          null,
          2
        ),
      });
    } finally {
      setBusy(false);
    }
  };

  const authCurl = node.apiKey.trim()
    ? ` \\\n  -H "Authorization: Bearer ${node.apiKey.trim()}"`
    : "";
  const bodyCurl =
    bodyText.trim() && spec.method !== "GET" && spec.method !== "DELETE"
      ? ` \\\n  -H "Content-Type: application/json" \\\n  -d '${bodyText.replace(/\n\s*/g, " ")}'`
      : "";
  const curlSnippet = `curl -X ${spec.method} "${fullUrl}"${authCurl}${bodyCurl}`;

  const tsSnippet = `const res = await fetch("${fullUrl}", {\n  method: "${spec.method}",${
    node.apiKey.trim() || bodyCurl
      ? `\n  headers: {${
          bodyCurl ? `\n    "Content-Type": "application/json",` : ""
        }${
          node.apiKey.trim()
            ? `\n    Authorization: "Bearer ${node.apiKey.trim()}",`
            : ""
        }\n  },`
      : ""
  }${
    bodyText.trim() && spec.method !== "GET" && spec.method !== "DELETE"
      ? `\n  body: JSON.stringify(${bodyText.replace(/\n/g, "\n  ")}),`
      : ""
  }\n});\nconst data = await res.json();`;

  return (
    <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
      {/* Endpoint Catalog */}
      <Card className="lg:col-span-4 py-2">
        <ScrollArea className="h-[560px]">
          <div className="p-2 space-y-1">
            {ENDPOINTS.map((ep) => {
              const active = ep.id === spec.id;
              return (
                <button
                  key={ep.id}
                  type="button"
                  onClick={() => selectEndpoint(ep)}
                  className={`w-full flex items-center gap-2 px-2.5 py-2 rounded-md text-left transition-colors ${
                    active
                      ? "bg-muted text-foreground"
                      : "hover:bg-muted/50 text-muted-foreground"
                  }`}
                >
                  <Badge
                    variant="outline"
                    className={`font-mono text-[10px] w-14 justify-center shrink-0 ${METHOD_COLORS[ep.method]}`}
                  >
                    {ep.method}
                  </Badge>
                  <span className="font-mono text-xs truncate">{ep.path}</span>
                </button>
              );
            })}
          </div>
        </ScrollArea>
      </Card>

      {/* Interactive Workbench */}
      <Card className="lg:col-span-8 py-4 flex flex-col">
        <CardHeader className="px-4 pb-3 space-y-3">
          <div className="flex items-center gap-2">
            <Badge
              variant="outline"
              className={`font-mono text-xs ${METHOD_COLORS[spec.method]}`}
            >
              {spec.method}
            </Badge>
            <CardTitle className="font-mono text-xs truncate flex-1">
              {fullUrl}
            </CardTitle>
            <Button size="sm" disabled={busy} onClick={send}>
              <Play className="size-3.5 mr-1.5" />
              Send
            </Button>
          </div>
          {spec.hasHostParam && (
            <div className="flex items-center gap-2">
              <span className="font-mono text-xs text-muted-foreground shrink-0">
                {"{host}"}
              </span>
              <Input
                value={hostParam}
                onChange={(e) => setHostParam(e.target.value)}
                className="h-8 font-mono text-xs"
              />
            </div>
          )}
        </CardHeader>

        <CardContent className="px-4 flex-1 flex flex-col gap-3">
          {spec.method !== "GET" && spec.method !== "DELETE" && (
            <textarea
              value={bodyText}
              onChange={(e) => setBodyText(e.target.value)}
              rows={6}
              spellCheck={false}
              className="w-full rounded-lg border bg-muted/30 p-3 font-mono text-xs outline-none focus:border-ring resize-none"
            />
          )}

          <Tabs defaultValue="response" className="flex-1 flex flex-col">
            <div className="flex items-center justify-between">
              <TabsList>
                <TabsTrigger value="response">Response</TabsTrigger>
                <TabsTrigger value="curl">cURL</TabsTrigger>
                <TabsTrigger value="ts">TypeScript</TabsTrigger>
              </TabsList>
              {response && (
                <div className="flex items-center gap-1.5">
                  <Badge
                    variant={response.status >= 200 && response.status < 300 ? "secondary" : "destructive"}
                    className="font-mono text-[10px]"
                  >
                    {response.status || "ERR"}
                  </Badge>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    {response.elapsedMs} ms
                  </Badge>
                </div>
              )}
            </div>

            <TabsContent value="response" className="mt-2 flex-1">
              <ScrollArea className="h-[260px] rounded-lg border bg-muted/30 p-3">
                <pre className="font-mono text-xs whitespace-pre-wrap break-all">
                  {response ? response.body : "{}"}
                </pre>
              </ScrollArea>
            </TabsContent>

            <TabsContent value="curl" className="mt-2 relative">
              <Button
                size="icon-xs"
                variant="outline"
                className="absolute top-2 right-2 z-10"
                onClick={() => {
                  navigator.clipboard.writeText(curlSnippet);
                  toast.success("Copied cURL");
                }}
              >
                <Copy className="size-3" />
              </Button>
              <ScrollArea className="h-[260px] rounded-lg border bg-muted/30 p-3">
                <pre className="font-mono text-xs whitespace-pre-wrap">
                  {curlSnippet}
                </pre>
              </ScrollArea>
            </TabsContent>

            <TabsContent value="ts" className="mt-2 relative">
              <Button
                size="icon-xs"
                variant="outline"
                className="absolute top-2 right-2 z-10"
                onClick={() => {
                  navigator.clipboard.writeText(tsSnippet);
                  toast.success("Copied TypeScript");
                }}
              >
                <Copy className="size-3" />
              </Button>
              <ScrollArea className="h-[260px] rounded-lg border bg-muted/30 p-3">
                <pre className="font-mono text-xs whitespace-pre-wrap">
                  {tsSnippet}
                </pre>
              </ScrollArea>
            </TabsContent>
          </Tabs>
        </CardContent>
      </Card>
    </div>
  );
}
