"""First differences of the light layers of the last run: lightdiff.py [scenario substring] [n]"""
import json, os, sys
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
want, n = (sys.argv + ["", "3"])[1:3] if len(sys.argv) > 2 else ((sys.argv + [""])[1], "3")
out = os.path.join(ROOT, "parity-tests", "out")
newest = max((os.path.join(out, x) for x in os.listdir(out) if "atomic" in x and x.endswith(".json")), key=os.path.getmtime)
res = json.load(open(newest, encoding="utf8"))
def cells(v):
    if v is None: return None
    if isinstance(v, str): return v
    return [r if len(r) > 1 else r * 256 for r in v]
def show(v):
    return "none" if v is None else v if isinstance(v, str) else "rows"
for s in res:
    if not s["scenario_id"].startswith("light_") or want not in s["scenario_id"]: continue
    for name, c in s["checks"].items():
        if c["passed"]: continue
        p, a = c["expected"], c["actual"]
        out = []
        for l in sorted(set(p) | set(a), key=int):
            x, y = cells(p.get(l)), cells(a.get(l))
            if x == y: continue
            if isinstance(x, list) and isinstance(y, list):
                d = [(int(l) * 16 - 80 + j, z, w, x[j][z * 16 + w], y[j][z * 16 + w]) for j in range(16) for z in range(16) for w in range(16) if x[j][z * 16 + w] != y[j][z * 16 + w]]
                out.append(f"layer {l}: {len(d)} cells, y,z,x,P,A: {d[:int(n)]}")
            else:
                out.append(f"layer {l}: P {show(x)} A {show(y)}")
        print(s["scenario_id"], name, "|", "; ".join(out))
