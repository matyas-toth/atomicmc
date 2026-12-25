"""Record every clientbound packet of a session on Paper and AtomicMC and show where they differ.

usage: packet_trace.py <file.py> [--port P] [--full]
The file defines `probe(ctx, mark)`; `mark(name)` starts a new section. Everything received from the
login on is recorded as well (section "join"). Per section the multiset of (packet, payload) is compared;
entity ids and UUIDs handed out by the server are replaced by their order of appearance."""

import argparse
import collections
import importlib.util
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "parity-tests"))
os.environ.setdefault("PARITY_ATOMIC_BIN", os.path.join(ROOT, "target", "fast", "atomic-server.exe"))

from harness.dsl import Scenario, ScenarioContext  # noqa: E402
from harness import mc_protocol  # noqa: E402
from harness.mc_protocol import ProtocolClient  # noqa: E402
from harness.servers import ManagedServer  # noqa: E402

REPORT = json.load(open(os.path.join(ROOT, ".research", "paper-reports", "gen", "reports", "packets.json")))
NAMES = {
    phase: {v["protocol_id"]: k[10:] for k, v in REPORT[phase]["clientbound"].items()} for phase in ("play", "configuration", "login")
}
# Follow from the clock or from chunks compared elsewhere.
SKIP = {"keep_alive", "level_chunk_with_light", "light_update", "chunk_batch_start", "chunk_batch_finished", "bundle_delimiter", "set_time"}


class Tap:
    def __init__(self):
        self.sections = [("join", [])]

    def add(self, phase, pid, payload):
        self.sections[-1][1].append((NAMES[phase].get(pid, hex(pid)) if phase == "play" else f"{phase}:{NAMES[phase].get(pid, hex(pid))}", bytes(payload)))

    def mark(self, name):
        self.sections.append((name, []))


def run(mod, target, port):
    tap = Tap()
    phase = {"now": "login"}
    pop = ProtocolClient._try_pop_packet

    def popped(self):
        p = pop(self)
        if p is not None and self.username == "OracleA":
            ph = phase["now"]
            tap.add(ph, p[0], p[1])
            if ph == "login" and p[0] == mc_protocol.LOGIN_CB_FINISHED:
                phase["now"] = "configuration"
            elif ph == "configuration" and p[0] == mc_protocol.CFG_CB_FINISH:
                phase["now"] = "play"
        return p

    ProtocolClient._try_pop_packet = popped
    setup = dict(id="trace", category="probe", description="", run_fn=mod.probe)
    setup.update(getattr(mod, "SETUP", {}))
    sc = Scenario(**setup)
    srv = ManagedServer(target=target, port=port, seed=42424242, level_type=sc.level_type, difficulty=sc.difficulty)
    try:
        srv.start(timeout=240.0)
        srv.tenant_host = "probe.parity.local"
        bot = ProtocolClient.connect("127.0.0.1", port, username="OracleA", virtual_host=srv.tenant_host, view_distance=4)
        bot.drain(1.5)
        bot2 = None
        if getattr(mod, "TWO", False):
            tap.mark("second player joins")
            bot2 = ProtocolClient.connect("127.0.0.1", port, username="OracleB", virtual_host=srv.tenant_host, view_distance=4)
            bot2.drain(0.5)
            bot.drain(0.5)
        ctx = ScenarioContext(srv, bot, bot2, (160, 120, 0), sc)
        mod.probe(ctx, tap.mark)
        bot.drain(0.3)
        if bot2:
            tap.mark("second player leaves")
            bot2.close()
            bot.drain(0.5)
        bot.close()
        return tap.sections
    finally:
        ProtocolClient._try_pop_packet = pop
        srv.cleanup()


def show(p, full):
    h = p.hex()
    return h if full or len(h) < 240 else h[:240] + f"... ({len(p)} bytes)"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--port", type=int, default=36800)
    ap.add_argument("--full", action="store_true")
    a = ap.parse_args()
    spec = importlib.util.spec_from_file_location("trace_mod", a.file)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    res = [run(mod, t, a.port + i) for i, t in enumerate(("paper", "atomic"))]
    for (name, p), (_, q) in zip(*res):
        p, q = [[x for x in l if x[0] not in SKIP] for l in (p, q)]
        cp, cq = collections.Counter(p), collections.Counter(q)
        missing, extra = cp - cq, cq - cp
        print(f"== {name}: paper {len(p)} packets, atomic {len(q)}, equal {sum((cp & cq).values())}")
        kinds = collections.defaultdict(lambda: ([], []))
        for (k, b), n in missing.items():
            kinds[k][0].extend([b] * n)
        for (k, b), n in extra.items():
            kinds[k][1].extend([b] * n)
        for k, (m, e) in kinds.items():
            print(f"  {k}: paper {len(m)}, atomic {len(e)}")
            for tag, l in (("P", m), ("A", e)):
                for b in l[: 99 if a.full else 3]:
                    print(f"    {tag} {show(b, a.full)}")


main()
