"""Show how the last filtered parity run differs from the golden, token by token.

usage: pdiff.py <scenario prefix> [--max N] [--count]
"""

import difflib
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "parity-tests"))


def leaves(v, path=""):
    if isinstance(v, dict):
        for k, x in v.items():
            yield from leaves(x, f"{path}.{k}")
    elif isinstance(v, list):
        for i, x in enumerate(v):
            yield from leaves(x, f"{path}[{i}]")
    else:
        yield path, v


def show(a, b):
    ta, tb = (re.findall(r"[\w:.\-]+|[^\w\s]", str(x)) for x in (a, b))
    out = []
    for op, i, j, k, l in difflib.SequenceMatcher(None, ta, tb, autojunk=False).get_opcodes():
        if op != "equal":
            out.append(f"…{' '.join(ta[max(0, i - 6):i])} ⟨{' '.join(ta[i:j])} ⇒ {' '.join(tb[k:l])}⟩")
    return out


sys.stdout.reconfigure(encoding="utf8")


def main():
    want = sys.argv[1]
    limit = int(sys.argv[sys.argv.index("--max") + 1]) if "--max" in sys.argv else 400
    d = max((os.path.join(ROOT, "parity-tests", "out", x) for x in os.listdir(os.path.join(ROOT, "parity-tests", "out")) if "atomic" in x), key=os.path.getmtime)
    res = json.load(open(d, encoding="utf8"))
    if "--count" in sys.argv:
        bad = {sc["scenario_id"]: [k for k, c in sc["checks"].items() if not c["passed"]] or [str(sc["error"])[:80]] for sc in res if not sc["passed"]}
        print(f"{len(res) - len(bad)}/{len(res)} scenarios pass, {sum(map(len, bad.values()))} checks fail")
        for k, v in bad.items():
            print(" ", k, " ".join(v[:6]), "…" if len(v) > 6 else "")
        return
    n = 0
    for sc in res:
        if not sc["scenario_id"].startswith(want):
            continue
        for name, c in sc["checks"].items():
            if c["passed"]:
                continue
            print("-", sc["scenario_id"], name)
            e, g = dict(leaves(c["expected"])), dict(leaves(c["actual"]))
            for k in dict.fromkeys([*e, *g]):
                if e.get(k) != g.get(k):
                    for line in show(e.get(k), g.get(k)):
                        print("   ", k[:60], line[:300])
                        n += 1
                        if n > limit:
                            return


if __name__ == "__main__":
    main()
