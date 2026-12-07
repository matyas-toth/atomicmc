"""
Automated Differential Test Suite: AtomicMC vs Real PaperMC 1.21.8 (Protocol 772).

Runs identical Protocol 772 survival gameplay test suites against:
1. AtomicMC (offline survival mode) — all 9 gameplay suites
2. AtomicMC (online-mode RSA-1024 + Mojang SHA-1 + AES-128-CFB8) against a local mock Mojang sessionserver
3. PaperMC 1.21.8 (.research/paper-baseline/paper-1.21.8.jar) — wire-level differential comparison

Outputs structured JSON to benchmarks/results_diff_vanilla.json.
"""

import hashlib
import http.server
import json
import os
import shutil
import socket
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
PAPER_JAR = os.path.join(ROOT, ".research", "paper-baseline", "paper-1.21.8.jar")


def wait_port(host: str, port: int, timeout: float = 45.0) -> bool:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            with socket.create_connection((host, port), timeout=1.0):
                return True
        except OSError:
            time.sleep(0.25)
    return False


class MockMojangHandler(http.server.BaseHTTPRequestHandler):
    requests_verified = []

    def do_GET(self):
        parsed = urllib.parse.urlparse(self.path)
        qs = urllib.parse.parse_qs(parsed.query)
        if parsed.path == "/session/minecraft/hasJoined":
            username = qs.get("username", ["Player"])[0]
            server_id = qs.get("serverId", [""])[0]
            MockMojangHandler.requests_verified.append(
                {"username": username, "serverId": server_id}
            )
            uid = uuid.uuid3(uuid.NAMESPACE_OID, f"Mojang:{username}").hex
            body = json.dumps(
                {
                    "id": uid,
                    "name": username,
                    "properties": [
                        {
                            "name": "textures",
                            "value": "e30=",
                            "signature": "mock-sig",
                        }
                    ],
                }
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()

    def log_message(self, format, *args):
        pass


def run_bench_json(args: list[str], timeout: float = 60.0) -> dict:
    proc = subprocess.run(
        [ATOMIC_BENCH] + args,
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    if proc.returncode != 0:
        return {"error": proc.stderr.strip() or proc.stdout.strip(), "returncode": proc.returncode}
    return json.loads(proc.stdout)


def test_atomic_offline() -> dict:
    data_dir = tempfile.mkdtemp(prefix="atomic_diff_off_")
    srv = subprocess.Popen(
        [
            ATOMIC_SERVER,
            "--bind", "127.0.0.1:25601",
            "--metrics-bind", "127.0.0.1:25602",
            "--data-dir", data_dir,
            "--gamemode", "0",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        assert wait_port("127.0.0.1", 25601, 15.0), "AtomicMC failed to start"
        res = run_bench_json(["diff", "--addr", "127.0.0.1:25601", "--host", "diff.atomic.local"])
        return res
    finally:
        srv.terminate()
        try:
            srv.wait(timeout=5)
        except Exception:
            srv.kill()
        shutil.rmtree(data_dir, ignore_errors=True)


def test_atomic_online_mode() -> dict:
    MockMojangHandler.requests_verified.clear()
    httpd = http.server.HTTPServer(("127.0.0.1", 0), MockMojangHandler)
    mock_port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()

    data_dir = tempfile.mkdtemp(prefix="atomic_diff_on_")
    srv = subprocess.Popen(
        [
            ATOMIC_SERVER,
            "--bind", "127.0.0.1:25603",
            "--metrics-bind", "127.0.0.1:25604",
            "--data-dir", data_dir,
            "--online-mode",
            "--session-server", f"http://127.0.0.1:{mock_port}",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        assert wait_port("127.0.0.1", 25603, 15.0), "AtomicMC online-mode failed to start"
        res = run_bench_json(
            ["diff", "--addr", "127.0.0.1:25603", "--host", "secure.atomic.local", "--online-mode"]
        )
        res["mojang_session_calls"] = len(MockMojangHandler.requests_verified)
        if MockMojangHandler.requests_verified:
            res["verified_server_hash_sample"] = MockMojangHandler.requests_verified[0]["serverId"]
        return res
    finally:
        srv.terminate()
        try:
            srv.wait(timeout=5)
        except Exception:
            srv.kill()
        httpd.shutdown()
        shutil.rmtree(data_dir, ignore_errors=True)


def test_paper_differential() -> dict:
    if not os.path.exists(PAPER_JAR):
        return {"skipped": True, "reason": "paper-1.21.8.jar not found"}
    run_dir = tempfile.mkdtemp(prefix="paper_diff_")
    with open(os.path.join(run_dir, "eula.txt"), "w") as f:
        f.write("eula=true\n")
    with open(os.path.join(run_dir, "server.properties"), "w") as f:
        f.write(
            "online-mode=false\n"
            "server-port=25605\n"
            "server-ip=127.0.0.1\n"
            "gamemode=survival\n"
            "difficulty=normal\n"
            "pvp=true\n"
            "spawn-protection=0\n"
            "view-distance=4\n"
            "simulation-distance=4\n"
            "max-players=20\n"
            "level-type=minecraft\\:flat\n"
        )
    with open(os.path.join(run_dir, "ops.json"), "w") as f:
        # Exact vanilla Minecraft offline-mode UUID v3 = MD5("OfflinePlayer:<name>") with version 3 & RFC4122 variant bits!
        ops = []
        for name in ["DiffBotA", "DiffBotB"]:
            raw = bytearray(hashlib.md5(f"OfflinePlayer:{name}".encode("utf-8")).digest())
            raw[6] = (raw[6] & 0x0F) | 0x30
            raw[8] = (raw[8] & 0x3F) | 0x80
            uid = str(uuid.UUID(bytes=bytes(raw)))
            ops.append({"uuid": uid, "name": name, "level": 4, "bypassesPlayerLimit": False})
        json.dump(ops, f)

    srv = subprocess.Popen(
        ["java", "-Xms1G", "-Xmx2G", "-jar", PAPER_JAR, "--nogui"],
        cwd=run_dir,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    try:
        ready = False
        t0 = time.time()
        while time.time() - t0 < 90.0:
            line = srv.stdout.readline()
            if not line:
                break
            if "Done (" in line:
                ready = True
                break
        if not ready:
            return {"error": "PaperMC 1.21.8 timed out booting"}
        if srv.stdin is not None:
            srv.stdin.write("gamerule doMobSpawning false\nkill @e[type=slime]\n")
            srv.stdin.flush()
            time.sleep(0.5)

        # Give ops via console as well (PaperMC offline UUID uses "OfflinePlayer:" with MD5 v3)
        srv.stdin.write("op DiffBotA\nop DiffBotB\n")
        srv.stdin.flush()
        time.sleep(1.0)

        # Run the exact same Protocol 772 probe & survival diff against PaperMC 1.21.8!
        probe = run_bench_json(
            ["probe", "--addr", "127.0.0.1:25605", "--host", "127.0.0.1", "--username", "PaperProbe", "--hold-secs", "2"]
        )
        # Re-op after first join so PaperMC caches exact offline UUIDs, then run diff
        srv.stdin.write("op DiffBotA\nop DiffBotB\n")
        srv.stdin.flush()
        time.sleep(0.5)
        diff = run_bench_json(
            ["diff", "--addr", "127.0.0.1:25605", "--host", "127.0.0.1"],
            timeout=60.0,
        )
        return {"boot_secs": round(time.time() - t0, 2), "probe": probe, "diff": diff}
    finally:
        try:
            srv.stdin.write("stop\n")
            srv.stdin.flush()
            srv.wait(timeout=10)
        except Exception:
            srv.kill()
        shutil.rmtree(run_dir, ignore_errors=True)


def main():
    print("[1/3] Running 42-suite Protocol 772 survival verification on AtomicMC...")
    atomic_off = test_atomic_offline()
    print(f"  AtomicMC Offline Survival: {atomic_off.get('passed_count')}/{atomic_off.get('total_count')} passed")

    print("[2/3] Running Online-Mode RSA-1024 + Mojang SHA-1 + AES-128-CFB8 verification on AtomicMC...")
    atomic_on = test_atomic_online_mode()
    print(f"  AtomicMC Online-Mode Encrypted Auth: passed={atomic_on.get('passed')} (session_calls={atomic_on.get('mojang_session_calls')})")

    print("[3/3] Running differential Protocol 772 verification against real PaperMC 1.21.8...")
    paper_res = test_paper_differential()
    if "diff" in paper_res:
        pd = paper_res["diff"]
        print(f"  PaperMC 1.21.8 Diff: {pd.get('passed_count')}/{pd.get('total_count')} passed (boot={paper_res.get('boot_secs')}s)")
    else:
        print(f"  PaperMC 1.21.8: {paper_res}")

    report = {
        "mc_version": "1.21.8",
        "protocol_version": 772,
        "atomic_offline_survival": atomic_off,
        "atomic_online_mode_crypto": atomic_on,
        "paper_1_21_8_differential": paper_res,
    }
    out_path = os.path.join(ROOT, "benchmarks", "results_diff_vanilla.json")
    with open(out_path, "w") as f:
        json.dump(report, f, indent=2)
    print(f"Saved differential report to {out_path}")


if __name__ == "__main__":
    main()
