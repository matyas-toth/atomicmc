"""Prints what Paper answered: `golden.py "<scenario filter>" [width]`."""

import fnmatch
import glob
import json
import os
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "parity-tests", "golden")
width = int(sys.argv[2]) if len(sys.argv) > 2 else 240
for path in sorted(glob.glob(os.path.join(ROOT, "*", "*.json"))):
    name = os.path.basename(path)[:-5]
    if not any(fnmatch.fnmatch(name, f) for f in sys.argv[1].split(",")):
        continue
    print("##", name)
    for k, v in json.load(open(path, encoding="utf8"))["checks"].items():
        print("  ", k, json.dumps(v["value"], ensure_ascii=False)[:width])
