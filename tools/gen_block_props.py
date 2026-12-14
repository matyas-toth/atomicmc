"""Generate per-state block property bits for atomic-data from a Paper 1.21.8 runtime dump.

Dump: `.research/dumper/DumpBlockProps.java` -> `block_props_dump.json`.
Output: `crates/atomic-data/src/generated/state_props.bin` (u16 LE per global state id).

Bits: 0-2 PushReaction (NORMAL, DESTROY, BLOCK, IGNORE, PUSH_ONLY), 3 hasBlockEntity,
4-9 isFaceSturdy FULL for D,U,N,S,W,E, 10 UP CENTER support, 11 UP RIGID support,
12 isCollisionShapeFullBlock, 14 unbreakable (destroySpeed == -1).
"""

from __future__ import annotations

import json
import os
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DUMP = os.path.join(ROOT, ".research", "dumper", "block_props_dump.json")
OUT = os.path.join(ROOT, "crates", "atomic-data", "src", "generated", "state_props.bin")


def main() -> int:
    props = json.load(open(sys.argv[1] if len(sys.argv) > 1 else DUMP, encoding="utf-8"))["props"]
    with open(OUT, "wb") as f:
        for v in props:
            f.write(struct.pack("<H", v & 0xFFFF))
    print(f"wrote {len(props)} states -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
