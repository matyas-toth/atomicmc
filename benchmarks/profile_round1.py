"""Round 1 Profiling & Density Ramp Benchmark for AtomicMC.

Measures:
1. Mass Dormant Provisioning: 100,000 independent persistent Minecraft worlds (RAM, Disk, Idle CPU, Wake-on-join latency).
2. Simultaneous Active Server Density Ramp: 100 -> 500 -> 1,000 -> 2,000 simultaneous live Minecraft 1.21.8 worlds
   with real TCP protocol bots walking, placing/breaking blocks, and chatting at 20 TPS!
Safeguards host stability: checks free physical RAM before each tier and caps worker threads.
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
    # Wait for metrics endpoint
    for _ in range(100):
        try:
            get_hv_metrics()
            return proc
        except Exception:
            time.sleep(0.05)
    raise RuntimeError("atomic-server failed to start")


def stop_atomic(proc: subprocess.Popen):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except Exception:
            proc.kill()


def bench_dormant_100k() -> dict:
    print("\n=== TEST A: 100,000 INDEPENDENT PERSISTENT WORLDS (DORMANT / SERVERLESS) ===")
    data_dir = ROOT / ".research" / "bench_100k"
    if data_dir.exists():
        shutil.rmtree(data_dir)

    t0 = time.perf_counter()
    proc = start_atomic(data_dir, ["--provision-tenants", "100000", "--view-distance", "4", "--hibernate-ticks", "10"])
    boot_and_prov_s = time.perf_counter() - t0

    m0 = get_proc_metrics(proc.pid)
    t_idle = time.perf_counter()
    time.sleep(3)
    m1 = get_proc_metrics(proc.pid)
    idle_cpu_pct = ((m1["cpu_sec"] - m0["cpu_sec"]) / (time.perf_counter() - t_idle)) * 100.0
    hv = get_hv_metrics()

    # Cold-start wake latency across 50 random worlds out of 100,000
    cs_out = subprocess.check_output(
        [str(BENCH_BIN), "cold-start", "--addr", "127.0.0.1:25565", "--worlds", "50", "--prefix", "t", "--view-distance", "4"],
        text=True,
    )
    cs = json.loads(cs_out)

    # Wait 1.5s for hibernation back to 0
    time.sleep(1.5)
    hv_after = get_hv_metrics()
    m_after = get_proc_metrics(proc.pid)
    stop_atomic(proc)

    # Measure full cold-boot recovery time of 100,000 persisted worlds from disk!
    t_rec = time.perf_counter()
    proc2 = start_atomic(data_dir, ["--view-distance", "4", "--hibernate-ticks", "10"])
    recovery_ms = (time.perf_counter() - t_rec) * 1000.0
    m_rec = get_proc_metrics(proc2.pid)
    hv_rec = get_hv_metrics()
    stop_atomic(proc2)

    res = {
        "provisioned_worlds": hv["total_known_tenants"],
        "provision_time_sec": round(boot_and_prov_s, 3),
        "cold_recovery_from_disk_ms": round(recovery_ms, 2),
        "idle_working_set_mb": m_rec["ws_mb"],
        "idle_private_mb": m_rec["priv_mb"],
        "bytes_ram_per_dormant_world": round((m_rec["ws_mb"] * 1024 * 1024) / max(1, hv_rec["total_known_tenants"]), 1),
        "idle_cpu_pct_of_1_core": round(idle_cpu_pct, 3),
        "os_threads": m_rec["threads"],
        "os_handles": m_rec["handles"],
        "total_disk_mb": round(hv_rec["storage_disk_bytes"] / (1024 * 1024), 2),
        "bytes_disk_per_world": round(hv_rec["storage_disk_bytes"] / max(1, hv_rec["total_known_tenants"]), 1),
        "cold_start_50_worlds": cs,
        "hibernated_active_tenants": hv_after["active_tenants"],
        "post_hibernation_ws_mb": m_after["ws_mb"],
    }
    print(json.dumps(res, indent=2))
    return res


def bench_density_tier(tenants: int, vd: int = 4, compression: int = 256, shared_seed: int | None = None, hold_secs: int = 8) -> dict:
    label = f"{tenants} active worlds (vd={vd}, comp={compression}, shared_seed={shared_seed})"
    print(f"\n=== DENSITY TIER: {label} ===")
    data_dir = ROOT / ".research" / f"bench_density_{tenants}_{compression}"
    if data_dir.exists():
        shutil.rmtree(data_dir)

    extra = [
        "--view-distance", str(vd),
        "--compression", str(compression),
        "--hibernate-ticks", "20",
        "--io-threads", "3",
        "--tick-threads", "3",
    ]
    if shared_seed is not None:
        extra += ["--shared-seed", str(shared_seed)]

    proc = start_atomic(data_dir, extra)
    m_base = get_proc_metrics(proc.pid)
    if m_base.get("sys_free_gb", 0) < 4.5:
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
            "--join-concurrency", "128",
            "--prefix", "d",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )

    # Sample server metrics at peak concurrency while bots are holding!
    peak_hv = None
    peak_proc = None
    cpu_samples = []
    prev_cpu = None
    prev_t = None

    while bench_proc.poll() is None:
        time.sleep(1.0)
        try:
            hv = get_hv_metrics()
            pm = get_proc_metrics(proc.pid)
            now = time.perf_counter()
            if prev_cpu is not None and hv["active_tenants"] >= int(tenants * 0.9):
                cpu_pct = ((pm["cpu_sec"] - prev_cpu) / (now - prev_t)) * 100.0
                cpu_samples.append(cpu_pct)
            prev_cpu = pm["cpu_sec"]
            prev_t = now
            if peak_hv is None or hv["online_players"] >= peak_hv["online_players"]:
                peak_hv = hv
                peak_proc = pm
        except Exception:
            pass

    out, err = bench_proc.communicate()
    if bench_proc.returncode != 0:
        print("BENCH ERROR:", err)
        stop_atomic(proc)
        return {"error": err}

    bench_res = json.loads(out)
    # Let tenants hibernate after bots disconnect
    time.sleep(2.0)
    hv_post = get_hv_metrics()
    pm_post = get_proc_metrics(proc.pid)
    stop_atomic(proc)

    avg_cpu_cores = (sum(cpu_samples) / len(cpu_samples) / 100.0) if cpu_samples else 0.0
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
            "avg_mspt": peak_hv["avg_mspt"] if peak_hv else 0,
            "max_mspt": peak_hv["max_mspt"] if peak_hv else 0,
            "effective_tps": peak_hv["effective_tps"] if peak_hv else 0,
            "steady_cpu_cores_used": round(avg_cpu_cores, 3),
            "section_intern_hits": peak_hv["section_intern_hits"] if peak_hv else 0,
            "section_intern_misses": peak_hv["section_intern_misses"] if peak_hv else 0,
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


def main():
    results = {}
    results["dormant_100k"] = bench_dormant_100k()
    results["density_tiers"] = []
    for n in [100, 500, 1000, 2000]:
        r = bench_density_tier(n, vd=4, compression=256, shared_seed=None, hold_secs=8)
        results["density_tiers"].append(r)
        if r.get("skipped") or r.get("error"):
            break
    out_path = ROOT / "benchmarks" / "results_round1.json"
    out_path.write_text(json.dumps(results, indent=2), encoding="utf-8")
    print(f"\nSaved Round 1 profiling results to {out_path}")


if __name__ == "__main__":
    main()
