"""Server process managers for PaperMC 1.21.8 (reference oracle) and AtomicMC.

Both servers run in fresh temporary directories on caller-chosen ports for
parallel multi-worker execution (`--jobs N`), with deterministic configuration
and clean save/restart/shutdown lifecycles.
"""

from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from collections import deque

from .golden import sha256_file
from .mc_protocol import offline_uuid

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(REPO_ROOT, "tools", "dev"))
from research_dir import RESEARCH  # noqa: E402

PAPER_JAR = os.path.join(RESEARCH, "paper-baseline", "paper-1.21.8.jar")
PAPER_WARMUP_DIR = os.path.join(RESEARCH, "paper-baseline", "runs", "warmup")
# Overridable so a long suite run can use a snapshot copy while the release binary is rebuilt.
ATOMIC_BIN = os.environ.get("PARITY_ATOMIC_BIN") or os.path.join(REPO_ROOT, "target", "release", "atomic-server.exe")
PAPER_VERSION = "1.21.8"

_PAPER_HASH_CACHE: str | None = None


def get_paper_jar_sha256() -> str:
    global _PAPER_HASH_CACHE
    if _PAPER_HASH_CACHE is None:
        if not os.path.exists(PAPER_JAR):
            raise FileNotFoundError(f"Reference PaperMC 1.21.8 jar not found: {PAPER_JAR}")
        _PAPER_HASH_CACHE = sha256_file(PAPER_JAR)
    return _PAPER_HASH_CACHE


def wait_tcp(host: str, port: int, timeout: float = 30.0) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with socket.create_connection((host, port), timeout=0.5):
                return True
        except OSError:
            time.sleep(0.15)
    return False


def _link_or_copy_dir(src: str, dst: str) -> None:
    """Create a fast Windows directory junction (or symlink) to Paper's unpacked read-only cache."""
    if not os.path.isdir(src) or os.path.exists(dst):
        return
    if os.name == "nt":
        r = subprocess.run(
            ["cmd", "/c", "mklink", "/J", dst, src],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        if r.returncode == 0:
            return
    try:
        os.symlink(src, dst, target_is_directory=True)
    except OSError:
        shutil.copytree(src, dst)


def _safe_rmtree(path: str) -> None:
    """Remove temp run directory without following Windows junctions into warmup cache."""
    if not os.path.exists(path):
        return
    for name in ("cache", "libraries", "versions"):
        sub = os.path.join(path, name)
        if os.path.exists(sub):
            if os.name == "nt":
                subprocess.run(
                    ["cmd", "/c", "rmdir", sub],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
            elif os.path.islink(sub):
                os.unlink(sub)
    shutil.rmtree(path, ignore_errors=True)


class ManagedServer:
    """Common interface for a running PaperMC 1.21.8 or AtomicMC server instance."""

    def __init__(
        self,
        target: str,
        port: int,
        seed: int = 42424242,
        level_type: str = "flat",
        difficulty: str = "normal",
        run_dir: str | None = None,
    ) -> None:
        self.target = target
        self.port = port
        self.seed = seed
        self.level_type = level_type
        self.difficulty = difficulty
        self.own_dir = run_dir is None
        self.run_dir = run_dir or tempfile.mkdtemp(prefix=f"parity_{target}_{port}_")
        self.proc: subprocess.Popen | None = None
        self._lines: deque[str] = deque(maxlen=500)
        self._reader_thread: threading.Thread | None = None
        self._ready_event = threading.Event()
        self._saved_event = threading.Event()
        # AtomicMC hosts many worlds per process; each tenant is exported as its own server
        # directory (`<data-dir>/tenants/<host>/world`). Set by the runner after connecting.
        self.tenant_host: str | None = None

    @property
    def server_root(self) -> str:
        if self.target == "atomic" and self.tenant_host:
            return os.path.join(self.run_dir, "tenants", self.tenant_host.strip().rstrip(".").lower())
        return self.run_dir

    @property
    def world_dir(self) -> str:
        return os.path.join(self.server_root, "world")

    @property
    def nether_dir(self) -> str:
        return os.path.join(self.server_root, "world_nether", "DIM-1")

    @property
    def end_dir(self) -> str:
        return os.path.join(self.server_root, "world_the_end", "DIM1")

    def _drain_stdout(self) -> None:
        assert self.proc is not None and self.proc.stdout is not None
        for line in self.proc.stdout:
            s = line.rstrip("\r\n")
            self._lines.append(s)
            if "Done (" in s or "listening on" in s.lower() or "minecraft tcp" in s.lower():
                self._ready_event.set()
            if "Saved the game" in s or "saved" in s.lower():
                self._saved_event.set()

    def start(self, timeout: float = 120.0) -> None:
        if self.target == "paper":
            self._start_paper(timeout)
        elif self.target == "atomic":
            self._start_atomic(timeout)
        else:
            raise ValueError(f"Unknown target: {self.target}")

    def _start_paper(self, timeout: float) -> None:
        os.makedirs(self.run_dir, exist_ok=True)
        # Reuse read-only unpacked Paper libraries/versions so fresh worlds boot in ~10s
        for sub in ("cache", "libraries", "versions"):
            _link_or_copy_dir(os.path.join(PAPER_WARMUP_DIR, sub), os.path.join(self.run_dir, sub))

        with open(os.path.join(self.run_dir, "eula.txt"), "w", encoding="utf-8") as f:
            f.write("eula=true\n")

        lt_val = "minecraft\\:flat" if self.level_type == "flat" else "minecraft\\:normal"
        props_path = os.path.join(self.run_dir, "server.properties")
        if not os.path.exists(props_path):
            with open(props_path, "w", encoding="utf-8") as f:
                f.write(
                    "online-mode=false\n"
                    f"server-port={self.port}\n"
                    "server-ip=127.0.0.1\n"
                    "gamemode=survival\n"
                    f"difficulty={self.difficulty}\n"
                    "pvp=true\n"
                    "spawn-protection=0\n"
                    "view-distance=4\n"
                    "simulation-distance=4\n"
                    "max-players=20\n"
                    "allow-flight=true\n"
                    f"level-seed={self.seed}\n"
                    f"level-type={lt_val}\n"
                    "generate-structures=true\n"
                    "enable-command-block=true\n"
                )

        ops_path = os.path.join(self.run_dir, "ops.json")
        if not os.path.exists(ops_path):
            self._write_ops(ops_path)

        # Keep Paper's network anti-DDoS packet-limiter high and set CraftBukkit's
        # `incoming-packet-threshold` cooldown window to 0ms (exact Vanilla behavior;
        # Paper defaults to 300ms where >8 USE_ITEM/USE_ITEM_ON packets are silently dropped).
        cfg_dir = os.path.join(self.run_dir, "config")
        os.makedirs(cfg_dir, exist_ok=True)
        pg_path = os.path.join(cfg_dir, "paper-global.yml")
        if not os.path.exists(pg_path):
            with open(pg_path, "w", encoding="utf-8") as f:
                f.write(
                    "_version: 30\n"
                    "packet-limiter:\n"
                    "  all-packets:\n"
                    "    action: KICK\n"
                    "    interval: 7.0\n"
                    "    max-packet-rate: 50000.0\n"
                    "spam-limiter:\n"
                    "  incoming-packet-threshold: 0\n"
                )

        self._ready_event.clear()
        self.proc = subprocess.Popen(
            ["java", "-Xms512M", "-Xmx1536M", "-jar", PAPER_JAR, "--nogui"],
            cwd=self.run_dir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        self._reader_thread = threading.Thread(target=self._drain_stdout, daemon=True)
        self._reader_thread.start()
        if not self._ready_event.wait(timeout=timeout):
            tail = "\n".join(list(self._lines)[-20:])
            self.stop()
            raise TimeoutError(f"PaperMC failed to boot within {timeout}s:\n{tail}")
        if not wait_tcp("127.0.0.1", self.port, timeout=15.0):
            self.stop()
            raise TimeoutError(f"PaperMC port {self.port} did not accept TCP")

    @staticmethod
    def _write_ops(path: str) -> None:
        """The same operators for both servers."""
        ops = [{"uuid": str(offline_uuid(n)), "name": n, "level": 4, "bypassesPlayerLimit": False} for n in ("OracleA", "OracleB")]
        with open(path, "w", encoding="utf-8") as f:
            json.dump(ops, f)

    def _start_atomic(self, timeout: float) -> None:
        if not os.path.exists(ATOMIC_BIN):
            raise FileNotFoundError(f"AtomicMC release binary not found: {ATOMIC_BIN}")
        root = os.path.join(self.run_dir, "tenants", self.tenant_host or "127.0.0.1")
        os.makedirs(root, exist_ok=True)
        if not os.path.exists(os.path.join(root, "ops.json")):
            self._write_ops(os.path.join(root, "ops.json"))
        metrics_port = self.port + 1000
        if wait_tcp("127.0.0.1", self.port, timeout=0.05):
            raise RuntimeError(f"Port {self.port} is taken, likely by a server a killed run left behind")
        self._ready_event.clear()
        self.proc = subprocess.Popen(
            [
                ATOMIC_BIN,
                "--bind",
                f"127.0.0.1:{self.port}",
                "--metrics-bind",
                f"127.0.0.1:{metrics_port}",
                "--data-dir",
                self.run_dir,
                "--shared-seed",
                str(self.seed & 0xFFFFFFFFFFFFFFFF),
                "--level-type",
                self.level_type,
                "--view-distance",
                "4",
                "--gamemode",
                "0",
                "--no-mobs",
                "--hibernate-ticks",
                "12000",
            ],
            cwd=REPO_ROOT,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        self._reader_thread = threading.Thread(target=self._drain_stdout, daemon=True)
        self._reader_thread.start()
        if not wait_tcp("127.0.0.1", self.port, timeout=min(timeout, 20.0)):
            tail = "\n".join(list(self._lines)[-20:])
            self.stop()
            raise TimeoutError(f"AtomicMC failed to bind port {self.port}:\n{tail}")

    def send_console(self, cmd: str) -> None:
        if self.proc and self.proc.stdin:
            try:
                self.proc.stdin.write(cmd.rstrip("\n") + "\n")
                self.proc.stdin.flush()
            except OSError:
                pass

    def save_all(self, wait_secs: float = 2.0) -> None:
        # Identical console command for both targets; each must implement vanilla `save-all`.
        self._saved_event.clear()
        self.send_console("save-all flush")
        self._saved_event.wait(timeout=wait_secs)
        time.sleep(0.25)

    def stop(self) -> None:
        if self.proc is None:
            return
        if self.proc.poll() is None:
            # Identical graceful `stop` for both targets (kill only if it hangs).
            self.send_console("stop")
            try:
                self.proc.wait(timeout=15.0)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5.0)
        self.proc = None

    def restart(self, timeout: float = 120.0) -> None:
        self.save_all()
        self.stop()
        time.sleep(0.3)
        self.start(timeout=timeout)

    def cleanup(self) -> None:
        self.stop()
        if self.own_dir:
            _safe_rmtree(self.run_dir)
