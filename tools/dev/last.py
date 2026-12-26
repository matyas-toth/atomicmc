"""Print the failed checks of the last AtomicMC run in full: last.py <filter> [width]"""

import fnmatch
import json
import os
import sys

out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "parity-tests", "out")
d = max((os.path.join(out, x) for x in os.listdir(out) if "atomic" in x and x.endswith(".json")), key=os.path.getmtime)
width = int(sys.argv[2]) if len(sys.argv) > 2 else 1500
for sc in json.load(open(d, encoding="utf8")):
    for name, c in sc["checks"].items():
        path = f"{sc['scenario_id']}.{name}"
        if c["passed"] or not any(fnmatch.fnmatch(path, f) for f in sys.argv[1].split(",")):
            continue
        print(path)
        print("   P", json.dumps(c["expected"], ensure_ascii=False)[:width])
        print("   A", json.dumps(c["actual"], ensure_ascii=False)[:width])
