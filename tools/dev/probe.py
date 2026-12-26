"""Run a snippet against a fresh server of one or both targets and print what it returns.

usage: probe.py <file.py> [atomic|paper|both] [--port P]
The file defines `probe(ctx)`; `ctx` is the parity suite's ScenarioContext on a flat world. An
optional `SETUP = dict(...)` holds Scenario fields (difficulty, needs_second_bot, ...).
"""

import argparse
import importlib.util
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "parity-tests"))
os.environ.setdefault("PARITY_ATOMIC_BIN", os.path.join(ROOT, "target", "fast", "atomic-server.exe"))

from harness.dsl import Scenario, ScenarioContext  # noqa: E402
from harness.mc_protocol import ProtocolClient  # noqa: E402
from harness.servers import ManagedServer  # noqa: E402


def run(mod, target: str, port: int):
    setup = dict(id="probe", category="probe", description="", run_fn=mod.probe, use_tick_freeze=False)
    setup.update(getattr(mod, "SETUP", {}))
    sc = Scenario(**setup)
    srv = ManagedServer(target=target, port=port, seed=42424242, level_type=sc.level_type, difficulty=sc.difficulty)
    try:
        srv.tenant_host = "probe.parity.local"
        srv.start(timeout=240.0)
        kw = dict(virtual_host=srv.tenant_host, view_distance=4)
        bot = ProtocolClient.connect("127.0.0.1", port, username="OracleA", **kw)
        bot2 = ProtocolClient.connect("127.0.0.1", port, username="OracleB", **kw) if sc.needs_second_bot else None
        ctx = ScenarioContext(srv, bot, bot2, (160, 120, 0), sc)
        ctx.setup_arena()
        out = mod.probe(ctx)
        for b in (bot2, bot):
            if b is not None:
                b.close()
        return out if out is not None else ctx.checks
    finally:
        srv.cleanup()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("target", nargs="?", default="both")
    ap.add_argument("--port", type=int, default=36500)
    a = ap.parse_args()
    spec = importlib.util.spec_from_file_location("probe_mod", a.file)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    res = {}
    for i, t in enumerate(("paper", "atomic") if a.target == "both" else (a.target,)):
        res[t] = run(mod, t, a.port + i)
        print(f"== {t}")
        print(json.dumps(res[t], indent=1, default=str))
    if len(res) == 2:
        print("SAME" if json.dumps(res["paper"], default=str) == json.dumps(res["atomic"], default=str) else "DIFFERENT")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
