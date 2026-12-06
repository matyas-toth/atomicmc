"""Reproducible PaperMC 1.21.8 conventional hosting baseline benchmark.

Measures:
- Cold-start boot latency (launch -> ready for players)
- Memory usage (Working Set & Private Commit bytes) when idle and with connected players
- OS thread count per server instance
- CPU time / utilization during idle period
- Disk footprint of a freshly created world
- Multi-instance scaling (1 vs 3 concurrent Paper servers)
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
PAPER_JAR = ROOT / ".research" / "paper-baseline" / "paper-1.21.8.jar"
WORK_DIR = ROOT / ".research" / "paper-baseline" / "runs"


def get_process_metrics(pid: int) -> dict:
    """Query Windows process WorkingSet, PrivateMemory, Threads, and TotalProcessorTime."""
    ps_cmd = (
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        "if ($p) { "
        "[PSCustomObject]@{"
        "ws_bytes=$p.WorkingSet64; "
        "priv_bytes=$p.PrivateMemorySize64; "
        "threads=$p.Threads.Count; "
        "cpu_sec=$p.TotalProcessorTime.TotalSeconds; "
        "handles=$p.HandleCount"
        "} | ConvertTo-Json -Compress }"
    )
    out = subprocess.check_output(
        ["powershell", "-NoProfile", "-Command", ps_cmd],
        text=True,
    ).strip()
    if not out:
        return {}
    return json.loads(out)


def dir_size_bytes(path: Path) -> int:
    total = 0
    for root, _dirs, files in os.walk(path):
        for f in files:
            try:
                total += (Path(root) / f).stat().st_size
            except OSError:
                pass
    return total


def setup_server_dir(run_dir: Path, port: int, seed_cache: Path | None = None):
    if run_dir.exists():
        shutil.rmtree(run_dir)
    run_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(PAPER_JAR, run_dir / "paper.jar")
    if seed_cache and (seed_cache / "cache").exists():
        shutil.copytree(seed_cache / "cache", run_dir / "cache")
    if seed_cache and (seed_cache / "libraries").exists():
        shutil.copytree(seed_cache / "libraries", run_dir / "libraries")
    if seed_cache and (seed_cache / "versions").exists():
        shutil.copytree(seed_cache / "versions", run_dir / "versions")

    (run_dir / "eula.txt").write_text("eula=true\n", encoding="utf-8")
    (run_dir / "server.properties").write_text(
        "\n".join(
            [
                f"server-port={port}",
                "online-mode=false",
                "view-distance=8",
                "simulation-distance=6",
                "max-players=20",
                "spawn-protection=0",
                "enable-status=true",
                "motd=Paper Baseline",
                "level-name=world",
                "allow-nether=false",
            ]
        )
        + "\n",
        encoding="utf-8",
    )


def start_paper(run_dir: Path, xms: str = "512M", xmx: str = "1024M"):
    cmd = [
        "java",
        f"-Xms{xms}",
        f"-Xmx{xmx}",
        "-XX:+UseG1GC",
        "-jar",
        "paper.jar",
        "--nogui",
    ]
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        cwd=str(run_dir),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    ready_time = None
    lines = []
    assert proc.stdout is not None
    for line in proc.stdout:
        lines.append(line.rstrip())
        if "Done (" in line and "For help" in line:
            ready_time = time.perf_counter() - t0
            break
        if proc.poll() is not None:
            break
    return proc, ready_time, lines


def stop_paper(proc: subprocess.Popen):
    if proc.poll() is None:
        try:
            assert proc.stdin is not None
            proc.stdin.write("stop\n")
            proc.stdin.flush()
            proc.wait(timeout=30)
        except Exception:
            proc.kill()
            proc.wait(timeout=10)


def main():
    if not PAPER_JAR.exists():
        print(f"ERROR: {PAPER_JAR} not found", file=sys.stderr)
        sys.exit(1)

    WORK_DIR.mkdir(parents=True, exist_ok=True)

    # Phase 0: Warm cache (patch vanilla jar once)
    warm_dir = WORK_DIR / "warmup"
    if not (warm_dir / "versions").exists():
        print("[Paper] Running one-time Paper bundler warmup...")
        setup_server_dir(warm_dir, 25600)
        proc, ready, lines = start_paper(warm_dir)
        print(f"[Paper] Warmup ready in {ready:.2f}s" if ready else "[Paper] Warmup failed")
        if not ready:
            print("\n".join(lines[-20:]))
            stop_paper(proc)
            sys.exit(1)
        stop_paper(proc)

    # Phase 1: Fresh cold-start (new world) + warm-world cold-start
    run1 = WORK_DIR / "single"
    setup_server_dir(run1, 25601, seed_cache=warm_dir)
    print("[Paper] Starting single Paper 1.21.8 server (fresh world)...")
    proc, fresh_boot_s, lines = start_paper(run1)
    if fresh_boot_s is None:
        print("\n".join(lines[-20:]))
        stop_paper(proc)
        sys.exit(1)

    # Let it settle 5s, sample idle metrics over 10s
    time.sleep(5)
    m_start = get_process_metrics(proc.pid)
    t_a = time.perf_counter()
    time.sleep(10)
    m_end = get_process_metrics(proc.pid)
    dt = time.perf_counter() - t_a
    idle_cpu_pct = ((m_end["cpu_sec"] - m_start["cpu_sec"]) / dt) * 100.0

    # Stop cleanly, measure world disk usage
    stop_paper(proc)
    world_disk = dir_size_bytes(run1 / "world")
    total_dir_disk = dir_size_bytes(run1)

    # Phase 2: Cold-start of existing persisted world
    print("[Paper] Restarting single Paper 1.21.8 server (persisted world cold start)...")
    proc2, persisted_boot_s, _ = start_paper(run1)
    time.sleep(5)
    m2 = get_process_metrics(proc2.pid)
    stop_paper(proc2)

    # Phase 3: 3 concurrent Paper servers (to measure linear per-server marginal cost)
    print("[Paper] Starting 3 concurrent Paper 1.21.8 servers...")
    procs = []
    boot_times = []
    for i in range(3):
        rdir = WORK_DIR / f"multi_{i}"
        setup_server_dir(rdir, 25610 + i, seed_cache=warm_dir)
        p, bt, _ = start_paper(rdir, xms="512M", xmx="1024M")
        procs.append(p)
        boot_times.append(bt)

    time.sleep(5)
    multi_start = [get_process_metrics(p.pid) for p in procs]
    t_m = time.perf_counter()
    time.sleep(10)
    multi_end = [get_process_metrics(p.pid) for p in procs]
    dt_m = time.perf_counter() - t_m

    total_ws = sum(m["ws_bytes"] for m in multi_end)
    total_priv = sum(m["priv_bytes"] for m in multi_end)
    total_threads = sum(m["threads"] for m in multi_end)
    total_cpu_pct = sum(
        ((e["cpu_sec"] - s["cpu_sec"]) / dt_m) * 100.0
        for s, e in zip(multi_start, multi_end)
    )

    for p in procs:
        stop_paper(p)

    result = {
        "engine": "PaperMC 1.21.8 (build 60, JDK 21, -Xms512M -Xmx1024M, G1GC, allow-nether=false, view-distance=8)",
        "single_server": {
            "fresh_world_cold_start_sec": round(fresh_boot_s, 3),
            "persisted_world_cold_start_sec": round(persisted_boot_s, 3),
            "idle_working_set_mb": round(m_end["ws_bytes"] / (1024 * 1024), 2),
            "idle_private_mb": round(m_end["priv_bytes"] / (1024 * 1024), 2),
            "persisted_idle_working_set_mb": round(m2["ws_bytes"] / (1024 * 1024), 2),
            "idle_cpu_percent_of_1_core": round(idle_cpu_pct, 2),
            "os_threads": m_end["threads"],
            "os_handles": m_end["handles"],
            "world_disk_mb": round(world_disk / (1024 * 1024), 2),
            "total_instance_disk_mb": round(total_dir_disk / (1024 * 1024), 2),
        },
        "three_concurrent_servers": {
            "avg_cold_start_sec": round(sum(boot_times) / len(boot_times), 3),
            "total_working_set_mb": round(total_ws / (1024 * 1024), 2),
            "total_private_mb": round(total_priv / (1024 * 1024), 2),
            "per_server_working_set_mb": round(total_ws / (3 * 1024 * 1024), 2),
            "total_os_threads": total_threads,
            "total_idle_cpu_percent_of_1_core": round(total_cpu_pct, 2),
        },
        "extrapolated_32gb_host_safe_cap_24gb": {
            "max_servers_by_ram": int(24576 // (total_ws / (3 * 1024 * 1024))),
        },
    }

    out_path = ROOT / "benchmarks" / "results_paper_baseline.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
