"""Build, run a filter against AtomicMC and list the differences grouped by what differs.

usage: bt.py <filter> [--jobs N] [--top N] [--each N] [--no-build] [--list]

Every line is one kind of difference (path, expected, actual) with the checks that show it.
"""

import json
import os
import re
import subprocess
import sys
import time
from collections import defaultdict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pdiff import ROOT, leaves  # noqa: E402


def opt(name, default):
    return int(sys.argv[sys.argv.index(name) + 1]) if name in sys.argv else default


def apart(a, b):
    """Both sides as text; long ones from where they part."""
    a, b = json.dumps(a), json.dumps(b)
    if max(len(a), len(b)) > 150:
        n = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        n = max(0, n - 40)
        a, b = ("…" if n else "") + a[n:], ("…" if n else "") + b[n:]
    return a[:190], b[:190]


def main():
    if "--no-build" not in sys.argv:
        r = subprocess.run(["cmd", "/c", "tools\\dev\\cargo_vc.cmd build --profile fast -p atomic-server"], cwd=ROOT, capture_output=True,
                           text=True, encoding="utf8", errors="replace")
        lines = r.stderr.splitlines()
        shown = [i for i, x in enumerate(lines) if re.match(r"(error|warning)", x)]
        for i in shown[:12]:
            print("\n".join(lines[i : i + 9]))
        if r.returncode:
            return
    started = time.time()
    run = subprocess.run([sys.executable, "tools/dev/parity.py", sys.argv[1], "--jobs", str(opt("--jobs", 8))], cwd=ROOT, capture_output=True,
                         text=True, encoding="utf8", errors="replace")
    out = os.path.join(ROOT, "parity-tests", "out")
    d = max((os.path.join(out, x) for x in os.listdir(out) if "atomic" in x and x.endswith(".json")), key=os.path.getmtime)
    if os.path.getmtime(d) < started:
        print("The run wrote no results:", (run.stdout + run.stderr)[-3000:])
        return
    res = json.load(open(d, encoding="utf8"))
    total = bad = 0
    groups = defaultdict(list)
    for sc in res:
        if sc.get("error"):
            groups[("ERROR", str(sc["error"])[:120], "")].append(sc["scenario_id"])
        for name, c in sc["checks"].items():
            total += 1
            if c["passed"]:
                continue
            bad += 1
            e, g = dict(leaves(c["expected"])), dict(leaves(c["actual"]))
            where = f"{sc['scenario_id']}.{name}"
            # Lists shift when something is missing: compare what is in them, not the places.
            lists = lambda v: defaultdict(list, {})
            ea, ga = lists(e), lists(g)
            for src, dst in ((e, ea), (g, ga)):
                for k, v in src.items():
                    dst[re.sub(r"(type\d+|\?)#\d+", "E", re.sub(r"\[\d+\]", "[]", k))].append(v)
            for k in dict.fromkeys([*ea, *ga]):
                a, b = list(ea[k]), list(ga[k])
                for v in list(a):
                    if v in b:
                        a.remove(v)
                        b.remove(v)
                if a or b:
                    groups[(k, *apart(a, b))].append(where)
    print(f"{total - bad}/{total} checks pass, {sum(1 for s in res if s['passed'])}/{len(res)} scenarios")
    if "--list" in sys.argv:
        print("\n".join(s["scenario_id"] for s in res if not s["passed"]))
    # What the same checks show belongs together.
    same = defaultdict(list)
    for k, w in groups.items():
        same[tuple(w)].append(k)
    for w, ks in sorted(same.items(), key=lambda x: -len(x[0]))[: opt("--top", 60)]:
        print(f"{len(w):4} {' '.join(w[: opt('--each', 3)])}")
        for k, a, b in ks[: opt("--keys", 6)]:
            print(f"       {k}  {a} => {b}")


sys.stdout.reconfigure(encoding="utf8")
main()
