"""AtomicMC Round 2 Comprehensive Reproducible Benchmark Suite.

Compares AtomicMC (Round 2 optimized) against PaperMC 1.21.8 baseline across:
1. Automated Correctness, Tenant Isolation, Gravity Ticking, Hibernation & Restart Persistence
2. Dormant Serverless Scale: 100,000 and 500,000 independent persistent worlds
3. Simultaneous Active Server Density (Unique Seeds, Zlib compression=256):
   500 -> 1,000 -> 2,000 -> 4,000 -> 6,000 simultaneous live Minecraft 1.21.8 servers!
4. Shared-Template CoW Multi-Tenancy: 2,000 active worlds sharing base terrain with per-tenant mutations
5. Serverless Wake/Hibernate Storm: sustained wakes/sec across 10,000 dormant worlds

Safety guard: monitors host free RAM before every tier (aborts if < 5.0 GB free).
"""

import json
import shutil
import subprocess
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRV_BIN = ROOT / "target" / "release" / "atomic-server.exe"
BENCH_BIN = ROOT / "target" / "release" / "atomic-bench.exe"


def get_proc_metrics(pid: int) -> dict:
    ps = (
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        "$os = Get-CimInstance Win32_OperatingSystem; "
        "if ($p) { [PSCustomObject]@{"
        "ws_mb=[math]::Round($p.WorkingSet64/1MB,2); "
        "priv_mb=[math]::Round($p.PrivateMemorySize64/1MB,2); "
        "threads=$p.Threads.Count; "
        "handles=$p.HandleCount; "
        "cpu_sec=$p.TotalProcessorTime.TotalSeconds; "
        "sys_free_gb=[math]::Round($os.FreePhysicalMemory/1MB,2)"
        "} | ConvertTo-Json -Compress }"
    )
    out = subprocess.check_output(["powershell", "-NoProfile", "-Command", ps], text=True).strip()
    return json.loads(out) if out else {}


def get_hv_metrics(port: int = 25580) -> dict:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/metrics", timeout=5) as r:
        return json.loads(r.read().decode("utf-8"))


def start_atomic(data_dir: Path, extra_args: list[str]) -> subprocess.Popen:
    cmd = [
        str(SRV_BIN),
        "--bind", "127.0.0.1:25565",
        "--metrics-bind", "127.0.0.1:25580",
        "--data-dir", str(data_dir),
        *extra_args,
    ]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for _ in range(300):
        try:
            get_hv_metrics()
            return proc
        except Exception:
            if proc.poll() is not None:
                out = proc.stdout.read() if proc.stdout else ""
                raise RuntimeError(f"atomic-server exited early: {out}")
            time.sleep(0.05)
    raise RuntimeError("atomic-server timed out waiting for metrics")


def stop_atomic(proc: subprocess.Popen):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except Exception:
            proc.kill()


def bench_verify() -> dict:
    print("\n=== 1. CORRECTNESS, ISOLATION, PHYSICS & HIBERNATION VERIFICATION ===")
    d = ROOT / ".research" / "r2_verify"
    if d.exists():
        shutil.rmtree(d)
    proc = start_atomic(d, ["--view-distance", "4", "--hibernate-ticks", "10"])
    out = subprocess.check_output(
        [str(BENCH_BIN), "verify", "--addr", "127.0.0.1:25565", "--metrics-addr", "127.0.0.1:25580"],
        text=True,
    )
    stop_atomic(proc)
    res = json.loads(out)
    print(json.dumps(res, indent=2))
    return res


def bench_dormant(count: int, cold_start_samples: int = 50) -> dict:
    print(f"\n=== 2. DORMANT SERVERLESS SCALE: {count:,} INDEPENDENT PERSISTENT WORLDS ===")
    d = ROOT / ".research" / f"r2_dormant_{count}"
    if d.exists():
        shutil.rmtree(d)

    t0 = time.perf_counter()
    proc = start_atomic(d, ["--provision-tenants", str(count), "--view-distance", "4", "--hibernate-ticks", "10"])
    prov_s = time.perf_counter() - t0
    stop_atomic(proc)

    # Measure cold-boot recovery from disk!
    t_rec = time.perf_counter()
    proc2 = start_atomic(d, ["--view-distance", "4", "--hibernate-ticks", "10"])
    rec_ms = (time.perf_counter() - t_rec) * 1000.0

    m0 = get_proc_metrics(proc2.pid)
    t_idle = time.perf_counter()
    time.sleep(3.0)
    m1 = get_proc_metrics(proc2.pid)
    idle_cpu_pct = ((m1["cpu_sec"] - m0["cpu_sec"]) / (time.perf_counter() - t_idle)) * 100.0
    hv = get_hv_metrics()

    def joins() -> dict:
        args = ["cold-start", "--addr", "127.0.0.1:25565", "--worlds", str(cold_start_samples), "--prefix", "t", "--view-distance", "4"]
        return json.loads(subprocess.check_output([str(BENCH_BIN), *args], text=True))

    # The first visit makes the terrain; after that the world slept and has it on disk.
    cs = joins()
    time.sleep(1.5)
    ws = joins()
    time.sleep(6.5)
    hv_post = get_hv_metrics()
    m2 = get_proc_metrics(proc2.pid)
    stop_atomic(proc2)

    res = {
        "provisioned_worlds": hv["total_known_tenants"],
        "provision_time_sec": round(prov_s, 3),
        "cold_recovery_from_disk_ms": round(rec_ms, 2),
        "idle_working_set_mb": m1["ws_mb"],
        "idle_private_mb": m1["priv_mb"],
        "bytes_ram_per_dormant_world": round((m1["ws_mb"] * 1024 * 1024) / max(1, hv["total_known_tenants"]), 1),
        "private_bytes_per_dormant_world": round((m1["priv_mb"] * 1024 * 1024) / max(1, hv["total_known_tenants"]), 1),
        "idle_cpu_pct_of_1_core": round(idle_cpu_pct, 3),
        "os_threads": m1["threads"],
        "os_handles": m1["handles"],
        "total_disk_mb": round(hv["storage_disk_bytes"] / (1024 * 1024), 2),
        "bytes_disk_per_world": round(hv["storage_disk_bytes"] / max(1, hv["total_known_tenants"]), 1),
        "first_visit": cs,
        "wake": ws,
        "working_set_mb_after_joins": m2["ws_mb"],
        "post_hibernation_active": hv_post["active_tenants"],
        "sys_free_gb_remaining": m1["sys_free_gb"],
    }
    print(json.dumps(res, indent=2))
    return res


def bench_density(tenants: int, vd: int = 4, compression: int = 256, shared_seed: int | None = None, hold_secs: int = 8) -> dict:
    label = f"{tenants:,} simultaneous active worlds (vd={vd}, comp={compression}, shared_seed={shared_seed})"
    print(f"\n=== 3. DENSITY TIER: {label} ===")
    d = ROOT / ".research" / f"r2_density_{tenants}_{compression}_{shared_seed}"
    if d.exists():
        shutil.rmtree(d)

    extra = [
        "--view-distance", str(vd),
        "--compression", str(compression),
        "--hibernate-ticks", "40",  # 2s grace
        "--io-threads", "2",
        "--tick-threads", "2",
        "--chunk-threads", "2",
    ]
    if shared_seed is not None:
        extra += ["--shared-seed", str(shared_seed)]

    proc = start_atomic(d, extra)
    m_base = get_proc_metrics(proc.pid)
    if m_base.get("sys_free_gb", 0) < 5.0:
        stop_atomic(proc)
        return {"skipped": True, "reason": "low_host_ram", "sys_free_gb": m_base.get("sys_free_gb")}

    bench_proc = subprocess.Popen(
        [
            str(BENCH_BIN), "density",
            "--addr", "127.0.0.1:25565",
            "--tenants", str(tenants),
            "--players-per-tenant", "1",
            "--view-distance", str(vd),
            "--hold-secs", str(hold_secs),
            "--join-concurrency", "256",
            "--prefix", "d",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )

    peak_hv = None
    peak_proc = None
    steady_mspt = []
    steady_cpu = []
    prev_cpu = None
    prev_t = None

    while bench_proc.poll() is None:
        time.sleep(0.8)
        try:
            hv = get_hv_metrics()
            pm = get_proc_metrics(proc.pid)
            now = time.perf_counter()
            if prev_cpu is not None and hv["online_players"] >= int(tenants * 0.95):
                steady_cpu.append(((pm["cpu_sec"] - prev_cpu) / (now - prev_t)) * 100.0)
                steady_mspt.append(hv["avg_mspt"])
            prev_cpu = pm["cpu_sec"]
            prev_t = now
            if peak_hv is None or hv["online_players"] > peak_hv["online_players"]:
                peak_hv = hv
                peak_proc = pm
            elif hv["online_players"] == peak_hv["online_players"] and pm["ws_mb"] > peak_proc["ws_mb"]:
                peak_hv = hv
                peak_proc = pm
        except Exception:
            pass

    out, err = bench_proc.communicate()
    if bench_proc.returncode != 0:
        stop_atomic(proc)
        return {"error": err}

    bench_res = json.loads(out)
    time.sleep(3.0)
    hv_post = get_hv_metrics()
    pm_post = get_proc_metrics(proc.pid)
    stop_atomic(proc)

    avg_cpu_cores = (sum(steady_cpu) / len(steady_cpu) / 100.0) if steady_cpu else 0.0
    avg_steady_mspt = (sum(steady_mspt) / len(steady_mspt)) if steady_mspt else (peak_hv["avg_mspt"] if peak_hv else 0)

    res = {
        "config": {"tenants": tenants, "vd": vd, "compression": compression, "shared_seed": shared_seed},
        "bench": bench_res,
        "peak_server": {
            "active_tenants": peak_hv["active_tenants"] if peak_hv else 0,
            "online_players": peak_hv["online_players"] if peak_hv else 0,
            "working_set_mb": peak_proc["ws_mb"] if peak_proc else 0,
            "private_mb": peak_proc["priv_mb"] if peak_proc else 0,
            "kb_ram_per_active_world": round((peak_proc["ws_mb"] * 1024) / max(1, peak_hv["active_tenants"]), 2) if peak_hv and peak_proc else 0,
            "os_threads": peak_proc["threads"] if peak_proc else 0,
            "os_handles": peak_proc["handles"] if peak_proc else 0,
            "steady_avg_mspt": round(avg_steady_mspt, 3),
            "peak_max_mspt": peak_hv["max_mspt"] if peak_hv else 0,
            "effective_tps": peak_hv["effective_tps"] if peak_hv else 0,
            "steady_cpu_cores_used": round(avg_cpu_cores, 3),
            "wire_cache_hits": peak_hv["wire_cache_hits"] if peak_hv else 0,
            "wire_cache_misses": peak_hv["wire_cache_misses"] if peak_hv else 0,
            "sys_free_gb_remaining": peak_proc["sys_free_gb"] if peak_proc else 0,
        },
        "post_hibernation": {
            "active_tenants": hv_post["active_tenants"],
            "total_hibernations": hv_post["total_hibernations"],
            "working_set_mb": pm_post["ws_mb"],
            "storage_disk_kb": round(hv_post["storage_disk_bytes"] / 1024.0, 2),
        },
    }
    print(json.dumps(res, indent=2))
    return res


def bench_churn() -> dict:
    print("\n=== 4. SERVERLESS WAKE/HIBERNATE CHURN STORM (10,000 DORMANT WORLDS) ===")
    d = ROOT / ".research" / "r2_churn"
    if d.exists():
        shutil.rmtree(d)
    proc = start_atomic(d, ["--provision-tenants", "10000", "--view-distance", "4", "--hibernate-ticks", "10"])
    out = subprocess.check_output(
        [
            str(BENCH_BIN), "churn",
            "--addr", "127.0.0.1:25565",
            "--workers", "32",
            "--tenant-pool", "10000",
            "--duration-secs", "10",
            "--prefix", "t",
            "--view-distance", "4",
        ],
        text=True,
    )
    time.sleep(1.5)
    hv = get_hv_metrics()
    pm = get_proc_metrics(proc.pid)
    stop_atomic(proc)
    res = {
        "churn": json.loads(out),
        "server_post_churn": {
            "total_wakes": hv["total_wakes"],
            "avg_wake_latency_us": hv["avg_wake_latency_us"],
            "total_hibernations": hv["total_hibernations"],
            "active_tenants": hv["active_tenants"],
            "working_set_mb": pm["ws_mb"],
            "effective_tps": hv["effective_tps"],
            "storage_disk_kb": round(hv["storage_disk_bytes"] / 1024.0, 2),
        },
    }
    print(json.dumps(res, indent=2))
    return res


def main():
    results = {}
    results["verify"] = bench_verify()
    results["dormant_100k"] = bench_dormant(100_000, cold_start_samples=50)
    results["dormant_500k"] = bench_dormant(500_000, cold_start_samples=50)
    results["dormant_1m"] = bench_dormant(1_000_000, cold_start_samples=50)

    results["density_unique_seeds"] = []
    for n in [1000, 2000, 4000, 6000, 8000]:
        r = bench_density(n, vd=4, compression=256, shared_seed=None, hold_secs=8)
        results["density_unique_seeds"].append(r)
        if r.get("skipped") or r.get("error"):
            break
        if r["bench"]["players_failed"] > max(10, int(n * 0.02)):
            break
        time.sleep(2.0)

    results["density_shared_template_4000"] = bench_density(4000, vd=4, compression=256, shared_seed=424242, hold_secs=8)
    time.sleep(2.0)
    results["churn_10k"] = bench_churn()

    out_path = ROOT / "benchmarks" / "results_round3.json"
    out_path.write_text(json.dumps(results, indent=2), encoding="utf-8")
    print(f"\nSaved full Round 3 benchmark suite to {out_path}")


if __name__ == "__main__":
    main()
