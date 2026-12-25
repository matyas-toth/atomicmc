"""Run a filtered AtomicMC parity comparison with a snapshot of the dev binary and print only
the failures.

usage: parity.py "<filter,filter|all>" [--jobs N] [--port P] [--len N] [--target paper]
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("filter")
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--port", type=int, default=29500)
    ap.add_argument("--len", type=int, default=260)
    ap.add_argument("--target", default="atomic")
    ap.add_argument("--bin", default=os.path.join(ROOT, "target", "fast", "atomic-server.exe"))
    a = ap.parse_args()
    env = dict(os.environ)
    snap = None
    if a.target == "atomic":
        # snapshot so the binary can be rebuilt while the run is going
        snap = os.path.join(ROOT, "target", f"parity-{os.getpid()}.exe")
        shutil.copy(a.bin, snap)
        env["PARITY_ATOMIC_BIN"] = snap
    cmd = [sys.executable, os.path.join(ROOT, "parity-tests", "run.py"), "--target", a.target, "--compare",
           "--jobs", str(a.jobs), "--base-port", str(a.port)]
    suffix = ""
    if a.filter != "all":
        cmd += ["--filter", a.filter]
        suffix = "_" + "".join(c if c.isalnum() else "_" for c in a.filter)[:60]
    t0 = time.time()
    out = subprocess.run(cmd, env=env, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if snap:
        try:
            os.remove(snap)
        except OSError:
            pass
    txt = out.stdout + out.stderr
    i = txt.find("=== PARITY")
    print(txt[i:] if i >= 0 else txt[-3000:])
    print(f"({time.time() - t0:.0f}s)")
    dump = os.path.join(ROOT, "parity-tests", "out", f"last_{a.target}_compare{suffix}.json")
    if i < 0 or not os.path.exists(dump):
        return 1
    for s in json.load(open(dump, encoding="utf-8")):
        if s["error"]:
            print(f"ERR {s['scenario_id']}: {s['error'][:300]}")
        for k, c in s["checks"].items():
            if not c["passed"]:
                if c["kind"] == "worldgen":
                    print(f"- {s['scenario_id']}: {str(c['diff'])[:a.len]}")
                    continue
                if isinstance(c["expected"], dict) and isinstance(c["actual"], dict):
                    print(f"- {s['scenario_id']}.{k}")
                    for line in report(c["expected"], c["actual"]):
                        print("    " + line[: a.len])
                    continue
                e, g = json.dumps(c["expected"]), json.dumps(c["actual"])
                print(f"- {s['scenario_id']}.{k} [{c['kind']}]\n    exp {e[:a.len]}\n    got {g[:a.len]}")
    return 0


sys.path.insert(0, os.path.join(ROOT, "parity-tests"))
from harness.packet_view import report  # noqa: E402

if __name__ == "__main__":
    raise SystemExit(main())
