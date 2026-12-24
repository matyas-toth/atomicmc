"""Pack the vanilla worldgen datapack (JSON), structure templates (NBT) and block state transform
tables into the archives embedded by `atomic-world`.

Usage: python tools/gen_worldgen_pack.py

`worldgen.bin`   zlib(repeated `u16 path length, path, u32 length, bytes`), minified JSON
`structures.bin` the same records uncompressed, every template deflated on its own (loaded lazily)
`transforms.bin` zlib(u16 deltas: rotate 90 clockwise, mirror LEFT_RIGHT, mirror FRONT_BACK), from
                 `tools/dumpers/DumpTransforms.java`
"""
import json
import os
import struct
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "dev"))
import nbt  # noqa: E402
from research_dir import RESEARCH  # noqa: E402

DATA = os.path.join(str(RESEARCH), "mojmap-classes", "data", "minecraft")
BIOMES = os.path.join(str(RESEARCH), "paper-reports", "gen", "reports", "biome_parameters", "minecraft")
OUT = os.path.join(HERE, "..", "crates", "atomic-world", "src", "worldgen", "data")


def files(root, ext):
    for base, _, names in os.walk(root):
        for n in sorted(names):
            if n.endswith(ext):
                p = os.path.join(base, n)
                yield os.path.relpath(p, DATA).replace("\\", "/")[: -len(ext)], p


def records(entries):
    raw = bytearray()
    for path, body in sorted(entries):
        b = path.encode()
        raw += struct.pack("<H", len(b)) + b + struct.pack("<I", len(body)) + body
    return bytes(raw)


def write(name, body, note=""):
    with open(os.path.join(OUT, name), "wb") as f:
        f.write(body)
    print(name, note, len(body), "bytes")


def strip(v):
    """Drop the `minecraft:` prefix everywhere (ids are looked up by path)."""
    if isinstance(v, dict):
        return {k: strip(x) for k, x in v.items()}
    if isinstance(v, list):
        return [strip(x) for x in v]
    if isinstance(v, str):
        return v.replace("minecraft:", "") if v.startswith(("minecraft:", "#minecraft:")) else v
    return v


def lstr(s):
    b = s.encode()
    return struct.pack("<I", len(b)) + b


def state_name(v):
    v = nbt.plain(v)
    name = v["Name"].replace("minecraft:", "")
    props = v.get("Properties")
    if props:
        name += "[" + ",".join("%s=%s" % kv for kv in sorted(props.items())) + "]"
    return name


def template(raw):
    """size u16x3 | palettes u16 | states per palette u16 | state names |
    blocks u32 | (x u8, y u8, z u8, state u16) per block, column wise |
    nbt u32 | (block index u32, kind string, snbt string) | entities u32 | (pos f64x3, block i32x3, id, snbt)"""
    root = nbt.read(raw)[1]
    size = [v[1] for v in root["size"][1]]
    palettes = root["palettes"][1] if "palettes" in root else [root["palette"]]
    out = bytearray(struct.pack("<3HHH", *size, len(palettes), len(palettes[0][1])))
    for p in palettes:
        for s in p[1]:
            out += lstr(state_name(s))
    blocks = [b[1] for b in root["blocks"][1]]
    out += struct.pack("<I", len(blocks))
    for axis in range(3):
        out += bytes(b["pos"][1][axis][1] for b in blocks)
    out += b"".join(struct.pack("<H", b["state"][1]) for b in blocks)
    data = []
    for i, b in enumerate(blocks):
        if "nbt" in b:
            tag = dict(b["nbt"][1])
            kind = tag.pop("id", (8, ""))[1]
            for k in ("x", "y", "z"):
                tag.pop(k, None)
            if kind == "minecraft:jigsaw":
                p = nbt.plain(b["nbt"])
                body = "\0".join(
                    str(p.get(k, d)).replace("minecraft:", "") if k != "final_state" else str(p.get(k, d))
                    for k, d in (("name", "empty"), ("pool", "empty"), ("target", "empty"), ("joint", ""),
                                 ("final_state", "minecraft:air"), ("placement_priority", 0), ("selection_priority", 0)))
            elif kind == "minecraft:structure_block":
                body = nbt.plain(b["nbt"]).get("metadata", "")
            else:
                body = nbt.snbt((10, tag))
            data.append((i, kind, body))
    out += struct.pack("<I", len(data))
    for i, kind, body in data:
        out += struct.pack("<I", i) + lstr(kind) + lstr(body)
    ents = [e[1] for e in root.get("entities", (9, []))[1]]
    out += struct.pack("<I", len(ents))
    for e in ents:
        tag = dict(e["nbt"][1])
        kind = tag.pop("id", (8, ""))[1]
        for k in ("UUID", "Pos", "UUIDMost", "UUIDLeast"):
            tag.pop(k, None)
        out += struct.pack("<3d3i", *(v[1] for v in e["pos"][1]), *(v[1] for v in e["blockPos"][1]))
        out += lstr(kind) + lstr(nbt.snbt((10, tag)))
    return zlib.compress(bytes(out), 9)


def main():
    os.makedirs(OUT, exist_ok=True)
    entries = []
    for sub in ("worldgen", "tags/worldgen", "tags/block", "tags/fluid", "loot_table/chests", "loot_table/archaeology",
                "loot_table/pots", "loot_table/spawners", "trial_spawner"):
        for path, p in files(os.path.join(DATA, *sub.split("/")), ".json"):
            with open(p, encoding="utf-8") as f:
                entries.append((path, json.dumps(strip(json.load(f)), separators=(",", ":")).encode()))
    keys = ("temperature", "humidity", "continentalness", "erosion", "depth", "weirdness")
    for dim in ("overworld", "nether"):
        with open(os.path.join(BIOMES, dim + ".json"), encoding="utf-8") as f:
            rows = []
            for e in json.load(f)["biomes"]:
                p, row = e["parameters"], []
                for k in keys:
                    v = p[k]
                    row += v if isinstance(v, list) else [v, v]
                rows.append(row + [p["offset"], strip(e["biome"])])
        entries.append(("biome_parameters/" + dim, json.dumps(rows, separators=(",", ":")).encode()))
    write("worldgen.bin", zlib.compress(records(entries), 9), "%d files" % len(entries))
    templates = []
    for path, p in files(os.path.join(DATA, "structure"), ".nbt"):
        with open(p, "rb") as f:
            templates.append((path[len("structure/"):], template(f.read())))
    write("structures.bin", records(templates), "%d templates" % len(templates))
    with open(os.path.join(str(RESEARCH), "dumper", "transforms.raw"), "rb") as f:
        write("transforms.bin", zlib.compress(f.read(), 9))


if __name__ == "__main__":
    main()
