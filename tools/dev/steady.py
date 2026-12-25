"""Record goldens and check with a second Paper run that nothing in them is up to chance.

usage: steady.py <filter> [--jobs N]
"""

import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
flt = sys.argv[1]
jobs = sys.argv[sys.argv.index("--jobs") + 1] if "--jobs" in sys.argv else "8"
subprocess.run([sys.executable, "tools/dev/record.py", flt, "--jobs", jobs, "--no-compare"], cwd=ROOT)
r = subprocess.run([sys.executable, "tools/dev/parity.py", flt, "--jobs", jobs, "--target", "paper", "--port", "43000"], cwd=ROOT,
                   capture_output=True, text=True, encoding="utf8", errors="replace")
print("\n".join(x[:300] for x in r.stdout.splitlines() if "100.00%" not in x))
