"""
Sustained Multi-Tenant Survival Gameplay Benchmark & Per-Subsystem Resource Cost Profiler.

Measures:
1. Per-subsystem CPU & RAM cost ablation across 500 simultaneous survival worlds:
   - baseline (movement + mining + terrain + caves + vitals + ambient mobs)
   - +fluids (water spread + lava/water obsidian/cobblestone mixing)
   - +redstone (continuous lever -> wire-graph BFS -> redstone lamp pulses)
   - +crafting (inventory clicks, 2x2 crafting, furnace placement)
   - +combat (hostile zombie spawning, melee attacks, 10-tick i-frames, food eating)
   - full (ALL survival subsystems active simultaneously!)
   - full_online_mode (ALL survival subsystems + 1024-bit RSA + AES-128-CFB8 stream encryption!)
2. Sustained Full-Survival Density Scaling (100, 500, 1,000, 2,000, 4,000 simultaneous survival worlds!)
3. Full System Resource Accounting (Server RSS/Working Set, Client Bot RSS/Working Set,
   Host CPU %, OS thread count, Disk WAL + Survival save growth, TPS, MSPT, and exact
   microsecond/tick breakdown per gameplay subsystem).

Hardened with:
- Per-trial wall-clock timeout: join_deadline + hold_secs + 120s (kills bench on timeout, records row).
- Incremental atomic writes to benchmarks/results_survival.json after every trial (never loses completed data).
- Selective trial execution via `--trials scale_4000` or `ATOMIC_BENCH_TRIALS=scale_4000` (merges into existing JSON).
- Peak-active metrics fallback whenever active_tenants < 90% of requested tenants.
"""

import argparse
import ctypes
import http.server
import json
import math
import os
import shutil
import subprocess
import tempfile
import threading
import time
import urllib.parse
import urllib.request
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ATOMIC_SERVER = os.path.join(ROOT, "target", "release", "atomic-server.exe")
ATOMIC_BENCH = os.path.join(ROOT, "target", "release", "atomic-bench.exe")
OUT_PATH = os.path.join(ROOT, "benchmarks", "results_survival.json")

ABLATION_TRIALS = [
    ("ablate_baseline", "baseline", False, 500, 10),
    ("ablate_fluids", "fluids", False, 500, 10),
    ("ablate_redstone", "redstone", False, 500, 10),
    ("ablate_crafting", "crafting", False, 500, 10),
    ("ablate_combat", "combat", False, 500, 10),
    ("ablate_full", "full", False, 500, 10),
    ("ablate_full_online", "full", True, 500, 10),
]

SCALING_TRIALS = [
    ("scale_100", "full", False, 100, 12),
    ("scale_500", "full", False, 500, 12),
    ("scale_1000", "full", False, 1000, 12),
    ("scale_2000", "full", False, 2000, 12),
    ("scale_4000", "full", False, 4000, 12),
]


def get_proc_stats(pid: int) -> dict:
    """Query exact Windows WorkingSet, PrivateBytes, ThreadCount, and CPU seconds via PowerShell."""
    cmd = (
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        "if ($p) { "
        "[PSCustomObject]@{ws=$p.WorkingSet64; pm=$p.PrivateMemorySize64; cpu=$p.CPU; threads=$p.Threads.Count} | ConvertTo-Json -Compress "
        "}"
    )
    r = subprocess.run(["powershell", "-NoProfile", "-Command", cmd], capture_output=True, text=True)
    if r.returncode == 0 and r.stdout.strip():
        try:
            d = json.loads(r.stdout.strip())
            return {
                "ws_mb": round(d["ws"] / (1024 * 1024), 2),
                "private_mb": round(d["pm"] / (1024 * 1024), 2),
                "cpu_secs": round(float(d.get("cpu") or 0.0), 3),
                "threads": int(d["threads"]),
            }
        except Exception:
            pass
    return {"ws_mb": 0.0, "private_mb": 0.0, "cpu_secs": 0.0, "threads": 0}


def get_host_free_ram_gb() -> float:
    class MEMORYSTATUSEX(ctypes.Structure):
        _fields_ = [
            ("dwLength", ctypes.c_ulong),
            ("dwMemoryLoad", ctypes.c_ulong),
            ("ullTotalPhys", ctypes.c_ulonglong),
            ("ullAvailPhys", ctypes.c_ulonglong),
            ("ullTotalPageFile", ctypes.c_ulonglong),
            ("ullAvailPageFile", ctypes.c_ulonglong),
            ("ullTotalVirtual", ctypes.c_ulonglong),
            ("ullAvailVirtual", ctypes.c_ulonglong),
            ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
        ]

    stat = MEMORYSTATUSEX()
    stat.dwLength = ctypes.sizeof(MEMORYSTATUSEX)
    ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(stat))
    return round(stat.ullAvailPhys / (1024 ** 3), 2)


def dir_size_bytes(path: str) -> int:
    total = 0
    for root, _, files in os.walk(path):
        for fn in files:
            try:
                total += os.path.getsize(os.path.join(root, fn))
            except OSError:
                pass
    return total


def fetch_metrics(port: int) -> dict:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/v1/metrics", timeout=5) as r:
        return json.loads(r.read().decode())


class FastMockMojang(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        parsed = urllib.parse.urlparse(self.path)
        qs = urllib.parse.parse_qs(parsed.query)
        username = qs.get("username", ["P"])[0]
        uid = uuid.uuid3(uuid.NAMESPACE_OID, f"Mojang:{username}").hex
        body = json.dumps({"id": uid, "name": username, "properties": []}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format, *args):
        pass


def load_report(path: str) -> dict:
    if os.path.exists(path):
        try:
            with open(path, "r") as f:
                data = json.load(f)
            if isinstance(data, dict):
                data.setdefault("mc_version", "1.21.8")
                data.setdefault("protocol_version", 772)
                data.setdefault("subsystem_ablation_500_worlds", [])
                data.setdefault("full_survival_density_scaling", [])
                return data
        except Exception:
            pass
    return {
        "mc_version": "1.21.8",
        "protocol_version": 772,
        "subsystem_ablation_500_worlds": [],
        "full_survival_density_scaling": [],
    }


def upsert_row(rows: list[dict], new_row: dict, ordered_labels: list[str]) -> list[dict]:
    by_label = {r.get("label"): r for r in rows if isinstance(r, dict) and r.get("label")}
    by_label[new_row["label"]] = new_row
    out = []
    seen = set()
    for lbl in ordered_labels:
        if lbl in by_label:
            out.append(by_label[lbl])
            seen.add(lbl)
    for r in rows:
        lbl = r.get("label") if isinstance(r, dict) else None
        if lbl and lbl not in seen:
            out.append(by_label[lbl])
            seen.add(lbl)
    if new_row["label"] not in seen:
        out.append(new_row)
    return out


def save_report_atomic(path: str, report: dict) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp_path = path + ".tmp"
    with open(tmp_path, "w") as f:
        json.dump(report, f, indent=2)
    os.replace(tmp_path, path)


def run_trial(
    label: str,
    tenants: int,
    workload: str,
    hold_secs: int = 12,
    online_mode: bool = False,
    mc_port: int = 25620,
    api_port: int = 25621,
    join_concurrency: int = 64,
    join_deadline_override: int | None = None,
) -> dict:
    data_dir = tempfile.mkdtemp(prefix=f"atomic_surv_{label}_")
    httpd = None
    extra_args = []
    if online_mode:
        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FastMockMojang)
        mp = httpd.server_address[1]
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        extra_args = ["--online-mode", "--session-server", f"http://127.0.0.1:{mp}"]

    join_deadline_secs = (
        join_deadline_override
        if join_deadline_override is not None
        else max(60, math.ceil(tenants / 20))
    )
    hard_timeout_secs = join_deadline_secs + hold_secs + 120

    srv = subprocess.Popen(
        [
            ATOMIC_SERVER,
            "--bind", f"127.0.0.1:{mc_port}",
            "--metrics-bind", f"127.0.0.1:{api_port}",
            "--data-dir", data_dir,
            "--gamemode", "0",
            "--view-distance", "4",
        ] + extra_args,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    bench = None
    try:
        for _ in range(60):
            try:
                fetch_metrics(api_port)
                break
            except Exception:
                time.sleep(0.15)

        srv_before = get_proc_stats(srv.pid)
        t_wall0 = time.time()

        bench_cmd = [
            ATOMIC_BENCH,
            "survival",
            "--addr", f"127.0.0.1:{mc_port}",
            "--tenants", str(tenants),
            "--players-per-tenant", "1",
            "--view-distance", "4",
            "--hold-secs", str(hold_secs),
            "--join-concurrency", str(join_concurrency),
            "--prefix", f"{label}-",
            "--workload", workload,
            "--join-deadline-secs", str(join_deadline_secs),
        ]
        bench = subprocess.Popen(
            bench_cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

        # Sample peak server & client stats during steady-state hold, with hard wall-clock timeout!
        peak_srv = {"ws_mb": 0.0, "private_mb": 0.0, "threads": 0}
        peak_cli = {"ws_mb": 0.0, "private_mb": 0.0, "threads": 0}
        steady_metrics = None
        peak_active_metrics = None
        peak_active_count = -1
        timed_out = False

        while bench.poll() is None:
            if (time.time() - t_wall0) > hard_timeout_secs:
                timed_out = True
                try:
                    bench.kill()
                except Exception:
                    pass
                break
            time.sleep(1.5)
            st = get_proc_stats(srv.pid)
            ct = get_proc_stats(bench.pid)
            if st["ws_mb"] > peak_srv["ws_mb"]:
                peak_srv = st
            if ct["ws_mb"] > peak_cli["ws_mb"]:
                peak_cli = ct
            try:
                m = fetch_metrics(api_port)
                act = int(m.get("active_tenants", 0))
                if act >= peak_active_count:
                    peak_active_count = act
                    peak_active_metrics = m
                if act >= int(tenants * 0.9):
                    steady_metrics = m
            except Exception:
                pass

        try:
            out, err = bench.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            bench.kill()
            out, err = bench.communicate(timeout=5)
            timed_out = True

        wall_secs = max(0.1, time.time() - t_wall0)
        srv_after = get_proc_stats(srv.pid)
        srv_cpu_delta = max(0.0, srv_after["cpu_secs"] - srv_before["cpu_secs"])
        srv_avg_cores = round(srv_cpu_delta / wall_secs, 3)

        bench_json = {}
        if out and out.strip():
            try:
                bench_json = json.loads(out)
            except Exception:
                bench_json = {"error": f"invalid json: {out[:200]}", "stderr": err}
        elif timed_out:
            bench_json = {"error": f"trial timed out after {hard_timeout_secs}s"}
        else:
            bench_json = {"error": err}

        if steady_metrics is None:
            if peak_active_metrics is not None:
                steady_metrics = peak_active_metrics
            else:
                try:
                    steady_metrics = fetch_metrics(api_port)
                except Exception:
                    steady_metrics = {}

        # Poll briefly (up to 8s) for full auto-hibernation back to 0 active tenants!
        post_hib_metrics = {}
        hib_deadline = time.time() + 8.0
        while time.time() < hib_deadline:
            time.sleep(0.75)
            try:
                post_hib_metrics = fetch_metrics(api_port)
                if post_hib_metrics.get("active_tenants", -1) == 0:
                    break
            except Exception:
                pass

        disk_bytes = dir_size_bytes(data_dir)
        joined_ok = int(bench_json.get("players_joined_ok", 0))
        denom = max(1, joined_ok if joined_ok > 0 else max(1, peak_active_count))

        return {
            "label": label,
            "workload": workload,
            "online_mode": online_mode,
            "tenants": tenants,
            "timed_out": timed_out,
            "join_deadline_secs": join_deadline_secs,
            "hard_timeout_secs": hard_timeout_secs,
            "join_timed_out": bool(bench_json.get("join_timed_out", False)),
            "aborted_handles": int(bench_json.get("aborted_handles", 0)),
            "players_joined_ok": joined_ok,
            "players_failed": int(bench_json.get("players_failed", 0)),
            "sample_errors": bench_json.get("sample_errors", []),
            "peak_active_tenants_sampled": max(0, peak_active_count),
            "ramp_up_sec": float(bench_json.get("ramp_up_sec", 0.0)),
            "wall_secs": round(wall_secs, 2),
            "joins_per_sec": float(bench_json.get("joins_per_sec", 0.0)),
            "avg_playable_join_ms": float(bench_json.get("avg_playable_join_ms", 0.0)),
            "total_survival_actions": int(bench_json.get("total_survival_actions", 0)),
            "total_play_packets_rx": int(bench_json.get("total_play_packets_rx", 0)),
            "server_peak_ws_mb": peak_srv["ws_mb"],
            "kb_per_active_world": round((peak_srv["ws_mb"] * 1024.0) / denom, 2),
            "server_threads": peak_srv["threads"],
            "server_cpu_cores_used": srv_avg_cores,
            "client_peak_ws_mb": peak_cli["ws_mb"],
            "total_system_ws_mb": round(peak_srv["ws_mb"] + peak_cli["ws_mb"], 2),
            "host_free_ram_gb": get_host_free_ram_gb(),
            "disk_total_kb": round(disk_bytes / 1024.0, 1),
            "effective_tps": steady_metrics.get("effective_tps", 0.0),
            "avg_mspt": steady_metrics.get("avg_mspt", 0.0),
            "max_mspt": steady_metrics.get("max_mspt", 0.0),
            "subsystems_us_per_tick": {
                "fluids_us": steady_metrics.get("sub_fluids_us", 0.0),
                "redstone_us": steady_metrics.get("sub_redstone_us", 0.0),
                "furnaces_us": steady_metrics.get("sub_furnaces_us", 0.0),
                "vitals_us": steady_metrics.get("sub_vitals_us", 0.0),
                "mob_ai_us": steady_metrics.get("sub_mob_ai_us", 0.0),
                "items_us": steady_metrics.get("sub_items_us", 0.0),
            },
            "post_hibernation_active": post_hib_metrics.get("active_tenants", -1),
        }
    finally:
        if bench is not None and bench.poll() is None:
            try:
                bench.kill()
            except Exception:
                pass
        srv.terminate()
        try:
            srv.wait(timeout=5)
        except Exception:
            srv.kill()
        if httpd:
            httpd.shutdown()
        shutil.rmtree(data_dir, ignore_errors=True)


def parse_selected_trials(cli_trials: str | None) -> set[str] | None:
    raw = cli_trials if cli_trials is not None else os.environ.get("ATOMIC_BENCH_TRIALS", "")
    raw = raw.strip()
    if not raw or raw.lower() == "all":
        return None
    return {t.strip() for t in raw.split(",") if t.strip()}


def main():
    parser = argparse.ArgumentParser(description="AtomicMC Sustained Survival Benchmark & Profiler")
    parser.add_argument(
        "--trials",
        type=str,
        default=None,
        help="Comma-separated trial labels to run (e.g. 'scale_4000' or 'ablate_full,scale_1000'). Defaults to env ATOMIC_BENCH_TRIALS or all.",
    )
    parser.add_argument(
        "--fresh",
        action="store_true",
        help="Ignore any existing results_survival.json instead of merging into it.",
    )
    args = parser.parse_args()

    selected = parse_selected_trials(args.trials)
    report = (
        {
            "mc_version": "1.21.8",
            "protocol_version": 772,
            "subsystem_ablation_500_worlds": [],
            "full_survival_density_scaling": [],
        }
        if args.fresh
        else load_report(OUT_PATH)
    )

    ablation_labels = [t[0] for t in ABLATION_TRIALS]
    scaling_labels = [t[0] for t in SCALING_TRIALS]

    run_ablation = [t for t in ABLATION_TRIALS if selected is None or t[0] in selected]
    run_scaling = [t for t in SCALING_TRIALS if selected is None or t[0] in selected]

    if run_ablation:
        print("=== PHASE 1: Per-Subsystem Cost Profiling (500 Simultaneous Survival Worlds) ===", flush=True)
        for label, wl, online, tenants, hold_secs in run_ablation:
            r = run_trial(label, tenants=tenants, workload=wl, hold_secs=hold_secs, online_mode=online)
            report["subsystem_ablation_500_worlds"] = upsert_row(
                report["subsystem_ablation_500_worlds"], r, ablation_labels
            )
            save_report_atomic(OUT_PATH, report)
            print(
                f"  {label:20s} | {r['players_joined_ok']:4d}/{tenants} (fail={r['players_failed']}) | "
                f"ramp={r['ramp_up_sec']:5.1f}s ({r['joins_per_sec']:5.1f}/s) | "
                f"{r['effective_tps']:5.2f} TPS | {r['avg_mspt']:6.3f} mspt | "
                f"Srv={r['server_peak_ws_mb']:6.2f} MB ({r['kb_per_active_world']:5.1f} KB/w) | "
                f"CPU={r['server_cpu_cores_used']:.2f}c | Hib->{r['post_hibernation_active']}"
                + (" [TIMED OUT]" if r["timed_out"] else ""),
                flush=True,
            )

    if run_scaling:
        print("\n=== PHASE 2: Sustained Full-Survival Density Scaling (All Subsystems Active) ===", flush=True)
        for label, wl, online, count, hold_secs in run_scaling:
            if get_host_free_ram_gb() < 6.0:
                print(f"  Stopping scaling safely at {count} (low free RAM headroom)", flush=True)
                break
            r = run_trial(label, tenants=count, workload=wl, hold_secs=hold_secs, online_mode=online)
            report["full_survival_density_scaling"] = upsert_row(
                report["full_survival_density_scaling"], r, scaling_labels
            )
            save_report_atomic(OUT_PATH, report)
            print(
                f"  {count:4d} survival worlds | {r['players_joined_ok']:4d}/{count} ok (fail={r['players_failed']}) | "
                f"ramp={r['ramp_up_sec']:5.1f}s ({r['joins_per_sec']:5.1f}/s) | "
                f"{r['effective_tps']:5.2f} TPS | {r['avg_mspt']:6.3f} mspt (max {r['max_mspt']:6.3f}) | "
                f"Srv={r['server_peak_ws_mb']:6.2f} MB ({r['kb_per_active_world']:5.1f} KB/w) | "
                f"Cli={r['client_peak_ws_mb']:6.2f} MB | CPU={r['server_cpu_cores_used']:.2f}c | "
                f"Hib->{r['post_hibernation_active']} | FreeRAM={r['host_free_ram_gb']} GB"
                + (" [TIMED OUT]" if r["timed_out"] else ""),
                flush=True,
            )

    save_report_atomic(OUT_PATH, report)
    print(f"\nSaved survival benchmark report to {OUT_PATH}", flush=True)


if __name__ == "__main__":
    main()
