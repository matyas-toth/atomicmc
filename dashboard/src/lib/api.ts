export interface HypervisorMetrics {
  active_tenants: number;
  total_known_tenants: number;
  online_players: number;
  global_tick: number;
  avg_mspt: number;
  max_mspt: number;
  effective_tps: number;
  total_wakes: number;
  avg_wake_latency_us: number;
  total_hibernations: number;
  section_intern_hits: number;
  section_intern_misses: number;
  section_resident_unique: number;
  section_bytes_deduped: number;
  wire_cache_hits: number;
  wire_cache_misses: number;
  wire_cache_entries: number;
  storage_disk_bytes: number;
  shared_protocol_bytes: number;
  est_active_tenant_ram_bytes: number;
  uptime_secs: number;
  mc_version: string;
  protocol_version: number;
  bind_addr: string;
}

export interface TenantSummary {
  host: string;
  state: "hot" | "frozen";
  pinned_hot: boolean;
  seed: string;
  gamemode: number;
  max_players: number;
  online_players: number;
  world_age: number;
  time_of_day: number;
  motd: string;
  modified_chunks: number;
  total_mutations: number;
  est_ram_bytes: number;
}

export interface PlayerSnapshot {
  entity_id: number;
  uuid: string;
  username: string;
  x: number;
  y: number;
  z: number;
  gamemode: number;
  held_slot: number;
}

export interface TenantDetail {
  summary: TenantSummary;
  players: PlayerSnapshot[];
  offline_players_count: number;
  mobs_count: number;
  scheduled_ticks: number;
}

export interface TenantListPage {
  total_known: number;
  active_total: number;
  frozen_total: number;
  items: TenantSummary[];
}

export interface ConsoleLine {
  ts: number;
  level: "INFO" | "CMD" | "CHAT" | "WARN" | string;
  text: string;
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  modified: number;
  is_editable: boolean;
}

export interface DirListing {
  path: string;
  entries: FileEntry[];
  total_bytes: number;
}

export interface FileContentResponse {
  path: string;
  name: string;
  size: number;
  content: string;
  is_binary: boolean;
}

export interface TenantSettings {
  difficulty: number;
  pvp: boolean;
  hunger: boolean;
  hardcore: boolean;
  allow_flight: boolean;
  whitelist_enabled: boolean;
  spawn_protection: number;
  view_distance: number;
  hibernate_after_secs: number;
  ambient_mobs: boolean;
  online_mode: boolean;
  enable_command_block: boolean;
  spawn_monsters: boolean;
  spawn_animals: boolean;
  allow_nether: boolean;
}

export interface TenantSettingsResponse {
  host: string;
  motd: string;
  max_players: number;
  gamemode: number;
  seed: string;
  settings: TenantSettings;
}

export interface WhitelistEntry {
  name: string;
  added_at: number;
}

export interface OpEntry {
  name: string;
  level: number;
  added_at: number;
}

export interface BanEntry {
  name: string;
  reason: string;
  created_at: number;
}

export interface AccessLists {
  whitelist: WhitelistEntry[];
  ops: OpEntry[];
  banned: BanEntry[];
}

export interface AccessResponse {
  whitelist_enabled: boolean;
  access: AccessLists;
}

export interface BackupSummary {
  id: string;
  name: string;
  created_at: number;
  size_bytes: number;
  block_deltas_count: number;
  players_count: number;
  seed: string;
}

export interface ScheduleTask {
  id: string;
  name: string;
  interval_secs: number;
  action: "command" | "backup" | "hibernate" | "restart" | string;
  payload: string;
  enabled: boolean;
  last_run_epoch: number | null;
  last_output: string | null;
}

export interface AuditEvent {
  ts: number;
  event: string;
  detail: string;
}

export interface AliasesResponse {
  primary: string;
  aliases: string[];
}

export interface NodeConnection {
  baseUrl: string;
  apiKey: string;
}

export const DEFAULT_NODE: NodeConnection = {
  baseUrl:
    process.env.NEXT_PUBLIC_ATOMIC_API_URL || "http://127.0.0.1:25580",
  apiKey: "",
};

export async function atomicRequest<T>(
  node: NodeConnection,
  method: string,
  path: string,
  body?: unknown
): Promise<{ status: number; elapsedMs: number; data: T }> {
  const url = `${node.baseUrl.replace(/\/+$/, "")}${path}`;
  const headers: Record<string, string> = {};
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
  }
  if (node.apiKey.trim()) {
    headers["Authorization"] = `Bearer ${node.apiKey.trim()}`;
  }
  const t0 = performance.now();
  const res = await fetch(url, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
    cache: "no-store",
  });
  const elapsedMs = Math.round((performance.now() - t0) * 100) / 100;
  const text = await res.text();
  let parsed: unknown = {};
  try {
    parsed = text ? JSON.parse(text) : {};
  } catch {
    parsed = { raw: text };
  }
  if (!res.ok) {
    const errMsg =
      (parsed as { error?: string })?.error || `HTTP ${res.status}`;
    throw new Error(errMsg);
  }
  return { status: res.status, elapsedMs, data: parsed as T };
}

export async function downloadTenantFile(
  node: NodeConnection,
  host: string,
  relPath: string,
  filename: string
): Promise<void> {
  const url = `${node.baseUrl.replace(/\/+$/, "")}/api/v1/tenants/${encodeURIComponent(
    host
  )}/files/download?path=${encodeURIComponent(relPath)}`;
  const headers: Record<string, string> = {};
  if (node.apiKey.trim()) {
    headers["Authorization"] = `Bearer ${node.apiKey.trim()}`;
  }
  const res = await fetch(url, { headers, cache: "no-store" });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status}`);
  }
  const blob = await res.blob();
  const objUrl = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = objUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(objUrl);
}

export function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const idx = result.indexOf(",");
      resolve(idx >= 0 ? result.slice(idx + 1) : result);
    };
    reader.onerror = () => reject(new Error("Failed to read file"));
    reader.readAsDataURL(file);
  });
}

export const GAMEMODE_LABELS: Record<number, string> = {
  0: "Survival",
  1: "Creative",
  2: "Adventure",
  3: "Spectator",
};

export const DIFFICULTY_LABELS: Record<number, string> = {
  0: "Peaceful",
  1: "Easy",
  2: "Normal",
  3: "Hard",
};

export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(
    units.length - 1,
    Math.floor(Math.log(bytes) / Math.log(1024))
  );
  const val = bytes / Math.pow(1024, i);
  return `${val >= 100 ? val.toFixed(0) : val >= 10 ? val.toFixed(1) : val.toFixed(2)} ${units[i]}`;
}

export function formatCompact(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return n.toLocaleString();
}

export function formatUptime(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

export function formatEpochTime(epochSecs: number): string {
  if (!epochSecs) return "—";
  const d = new Date(epochSecs * 1000);
  return d.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

export function formatEpochDateTime(epochSecs: number): string {
  if (!epochSecs) return "—";
  const d = new Date(epochSecs * 1000);
  return d.toLocaleString([], {
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}
