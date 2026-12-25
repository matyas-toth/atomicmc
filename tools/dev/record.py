"""Record goldens from Paper until every matching scenario has a current one, then compare AtomicMC.

usage: record.py <filter> [--jobs N] [--no-compare]
"""

import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def main():
    flt = sys.argv[1]
    jobs = sys.argv[sys.argv.index("--jobs") + 1] if "--jobs" in sys.argv else "6"
    todo = flt
    for attempt in range(4):
        r = subprocess.run([sys.executable, "parity-tests/run.py", "--target", "paper", "--record", "--jobs", jobs, "--filter", todo,
                            "--base-port", str(41000 + attempt * 200)], cwd=ROOT, capture_output=True, text=True, encoding="utf8", errors="replace")
        out = r.stdout + r.stderr
        last = [x for x in out.splitlines() if x.startswith("Recorded")]
        print(last[-1] if last else out[-1500:])
        failed = sorted(set(re.findall(r"RECORD ERROR \[([^\]]+)\]", out)))
        if last and last[-1].split()[1].split("/")[0] == last[-1].split()[1].split("/")[1]:
            break
        if failed:
            todo = ",".join(failed)
            jobs = "3"
    if "--no-compare" not in sys.argv:
        subprocess.run([sys.executable, "tools/dev/parity.py", flt, "--jobs", "8"], cwd=ROOT, stdout=subprocess.DEVNULL)
        subprocess.run([sys.executable, "tools/dev/pdiff.py", "", "--count"], cwd=ROOT)


main()
