"""Item stacks on the wire: where each of their components ends, so that a stack can be told apart
from what follows and its components put in order (they are a map; their order means nothing).

Every component is described by a little grammar: v varint, f float, d double, i int, b bool,
s string, n NBT, S item stack, u UUID, p position, h known-or-inline sound, H holder set,
(l X) list of X, (o X) optional X, (r X..) one after the other."""

from __future__ import annotations

from typing import Any

EFFECT_DETAILS: list[Any] = ["r", "v", "v", "b", "b", "b"]
EFFECT_DETAILS.append(["o", EFFECT_DETAILS])
EFFECT = ["r", "v", EFFECT_DETAILS]
EXPLOSION = ["r", "v", ["l", "i"], ["l", "i"], "b", "b"]
CONSUME = {0: ["r", ["l", EFFECT], "f"], 1: "H", 2: ["r"], 3: "f", 4: "h"}
BY_ID: dict[int, Any] = {
    1: "v", 2: "v", 3: "v", 4: ["r"], 5: "n", 6: "n", 7: "s", 8: ["l", "n"], 9: "v", 10: ["l", ["r", "v", "v"]],
    13: ["l", ["r", "v", "s", "d", "v", "v", "D"]], 14: ["r", ["l", "f"], ["l", "b"], ["l", "s"], ["l", "i"]], 15: ["r", "b", ["l", "v"]],
    16: "v", 17: ["r"], 18: "b", 20: ["r", "v", "f", "b"], 21: ["r", "f", "v", "h", "b", ["l", "C"]], 22: "S", 23: ["r", "f", ["o", "s"]],
    24: "s", 25: ["r", ["l", ["r", "H", ["o", "f"], ["o", "b"]]], "f", "v", "b"], 26: ["r", "v", "f"], 27: "v",
    28: ["r", "v", "h", ["o", "s"], ["o", "s"], ["o", "H"], "b", "b", "b", "b", "b", "h"], 29: "H", 30: ["r"], 31: "s", 32: ["l", "C"],
    33: ["r", "f", "f", ["l", ["r", "f", ["o", "H"], "f", "f"]], "f", "f", "f", ["o", "s"], ["o", "h"], ["o", "h"]],
    34: ["l", ["r", "v", "v"]], 35: "i", 36: "i", 37: "v", 39: "v", 40: ["l", "S"], 41: ["l", "S"],
    42: ["r", ["o", "v"], ["o", "i"], ["l", EFFECT], ["o", "s"]], 43: "f", 44: ["l", ["r", "v", "v"]], 45: ["l", ["r", "s", ["o", "s"]]],
    46: ["r", "s", ["o", "s"], "s", "v", ["l", ["r", "n", ["o", "n"]]], "b"], 47: ["r", "v", "v"], 49: "n", 50: "n", 51: "n",
    52: ["r", "b", "v"], 53: ["r", "b", "v"], 54: "v", 55: ["r", "b", "v"], 56: "s", 58: ["r", ["o", ["r", "s", "p"]], "b"], 59: EXPLOSION,
    60: ["r", "v", ["l", EXPLOSION]], 61: ["r", ["o", "s"], ["o", "u"], ["l", ["r", "s", "s", ["o", "s"]]]], 62: "s", 63: ["l", ["r", "v", "v"]],
    64: "v", 65: ["l", "v"], 66: ["l", "S"], 67: ["l", ["r", "s", "s"]], 68: ["l", ["r", "n", "v", "v"]], 71: "h", 86: ["r", "b", "v"],
}
# Components without a codec of their own travel as NBT, the variants of mobs as a number.
BY_ID |= {i: "n" for i in (0, 19, 38, 48, 57, 69, 70)} | {i: "v" for i in range(72, 96) if i != 86}


RECIPE_ENTRY = ["r", "R", "v", "v", ["o", ["l", "H"]]]
ADVANCEMENT = [["o", "s"], ["o", ["r", "n", "n", "S", "v", "F"]], ["l", ["l", "s"]], "b"]


def skip(r: Any, g: Any) -> None:
    if isinstance(g, list):
        op, rest = g[0], g[1:]
        if op == "r":
            for x in rest:
                skip(r, x)
        elif op == "l":
            for _ in range(r.read_varint()):
                skip(r, rest[0])
        elif r.read_bool():
            skip(r, rest[0])
        return
    if g == "v":
        r.read_varint()
    elif g == "s":
        n = r.read_varint()
        r.pos += n
    elif g in "fi":
        r.pos += 4
    elif g in "dp":
        r.pos += 8
    elif g == "u":
        r.pos += 16
    elif g == "b":
        r.pos += 1
    elif g == "n":
        skip_nbt(r, r.read_u8())
    elif g == "S":
        read_stack(r)
    elif g == "F":
        # Flags, the background they announce, and the place on the screen, which depends on the
        # order of a set of objects without a stable hash.
        flags = r.read_i32()
        skip(r, ["r", "s", "f"] if flags & 1 else "f")
        r.buf = bytes(r.buf[: r.pos]) + bytes(4) + bytes(r.buf[r.pos + 4 :])
        r.pos += 4
    elif g == "h":
        if r.read_varint() == 0:
            skip(r, ["r", "s", ["o", "f"]])
    elif g == "H":
        n = r.read_varint()
        skip(r, "s" if n == 0 else ["r", *["v"] * (n - 1)])
    elif g == "C":
        skip(r, CONSUME[r.read_varint()])
    elif g == "L":
        kind = r.read_varint()
        skip(r, [["r"], ["r"], "v", "S", "s", ["r", "L", "L", "v"], ["r", "L", "L"], ["l", "L"]][kind])
    elif g == "R":
        kind = r.read_varint()
        skip(r, [["r", ["l", "L"], "L", "L"], ["r", "v", "v", ["l", "L"], "L", "L"], ["r", "L", "L", "L", "L", "v", "f"], ["r", "L", "L", "L"],
                 ["r", "L", "L", "L", "L", "L"]][kind])
    elif g == "D":
        if r.read_varint() == 2:
            skip(r, "n")


def skip_nbt(r: Any, kind: int) -> None:
    size = {1: 1, 2: 2, 3: 4, 4: 8, 5: 4, 6: 8}
    if kind in size:
        r.pos += size[kind]
    elif kind in (7, 11, 12):
        n = r.read_i32()
        r.pos += n * {7: 1, 11: 4, 12: 8}[kind]
    elif kind == 8:
        n = int.from_bytes(r.buf[r.pos : r.pos + 2], "big")
        r.pos += 2 + n
    elif kind == 9:
        inner, n = r.read_u8(), r.read_i32()
        for _ in range(n):
            skip_nbt(r, inner)
    elif kind == 10:
        while inner := r.read_u8():
            n = int.from_bytes(r.buf[r.pos : r.pos + 2], "big")
            r.pos += 2 + n
            skip_nbt(r, inner)


def nbt_hex(r: Any, kind: int) -> str:
    """Payload of a tag with the entries of compounds in order; Java keeps them in hash maps."""
    start = r.pos
    if kind == 10:
        entries = []
        while inner := r.read_u8():
            at = r.pos
            r.pos += 2 + int.from_bytes(r.buf[at : at + 2], "big")
            name = bytes(r.buf[at : r.pos]).hex()
            entries.append(f"{inner:02x}{name}{nbt_hex(r, inner)}")
        return "".join(sorted(entries)) + "00"
    if kind == 9:
        inner, n = r.read_u8(), r.read_i32()
        head = bytes(r.buf[start : r.pos]).hex()
        return head + "".join(nbt_hex(r, inner) for _ in range(n))
    skip_nbt(r, kind)
    return bytes(r.buf[start : r.pos]).hex()


def read_stack(r: Any) -> str:
    """Hex of a stack with its components in order. One that is not understood takes the rest."""
    start = r.pos
    if r.read_varint() == 0:
        return "00"
    r.read_varint()
    added, removed = r.read_varint(), r.read_varint()
    head = bytes(r.buf[start : r.pos]).hex()
    parts = []
    for k in range(added):
        at = r.pos
        kind = r.read_varint()
        if kind not in BY_ID:
            r.pos = len(r.buf)
            return head + "".join(x for _, x in parts) + bytes(r.buf[at:]).hex()
        if BY_ID[kind] == "n":
            ident = bytes(r.buf[at : r.pos]).hex()
            tag = r.read_u8()
            parts.append((kind, f"{ident}{tag:02x}{nbt_hex(r, tag)}"))
            continue
        skip(r, BY_ID[kind])
        parts.append((kind, bytes(r.buf[at : r.pos]).hex()))
    gone = sorted(r.read_varint() for _ in range(removed))
    return head + "".join(x for _, x in sorted(parts)) + "".join(f"!{g}" for g in gone)
