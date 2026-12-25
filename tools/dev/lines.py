"""Failing checks of the last run that are lists of chat lines, one per line of output.

usage: lines.py <scenario substring> [width]"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pdiff import ROOT  # noqa: E402

out = os.path.join(ROOT, "parity-tests", "out")
d = max((os.path.join(out, x) for x in os.listdir(out) if "atomic" in x and x.endswith(".json")), key=os.path.getmtime)
width = int(sys.argv[2]) if len(sys.argv) > 2 else 170
sys.stdout.reconfigure(encoding="utf8")
short = lambda v: " | ".join(map(str, v)).replace("commands.", "").replace("minecraft:", "")[:width] if isinstance(v, list) else str(v)[:width]
for s in json.load(open(d, encoding="utf8")):
    if sys.argv[1] in s["scenario_id"]:
        for k, c in s["checks"].items():
            if not c["passed"]:
                print(f"{s['scenario_id'][11:]} {k}\n   P {short(c['expected'])}\n   A {short(c['actual'])}")
