"""Generate reference chunks with the real Paper server and dump them for `chunk_check`.

Usage: python tools/dev/paper_region.py <seed> <structures 0|1> <out dir> [chunk x,chunk z ...]

Every origin is a 16x16 chunk square per dimension, generated with ticking frozen. Output files
`<dim>_<seed>_<cx>_<cz>_s<0|1>.bin`: per chunk `cx i32, cz i32` (big endian), block state ids
(u16 LE, [y][z][x]) and quart biome names (Java UTF).
"""
import os
import struct
import sys
import time
import zlib

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
sys.path.insert(0, os.path.join(ROOT, "parity-tests"))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import nbt  # noqa: E402
from harness.registries import get_catalog  # noqa: E402
from harness.servers import ManagedServer  # noqa: E402

DIMS = {
    "overworld": ("minecraft:overworld", -64, 384),
    "nether": ("minecraft:the_nether", 0, 256),
    "end": ("minecraft:the_end", 0, 256),
}


def region_dir(root, dim):
    return {
        "overworld": os.path.join(root, "world", "region"),
        "nether": os.path.join(root, "world_nether", "DIM-1", "region"),
        "end": os.path.join(root, "world_the_end", "DIM1", "region"),
    }[dim]


def read_chunk(rdir, cx, cz, files):
    key = (cx >> 5, cz >> 5)
    if key not in files:
        path = os.path.join(rdir, "r.%d.%d.mca" % key)
        files[key] = open(path, "rb").read() if os.path.exists(path) else b""
    raw = files[key]
    if not raw:
        return None
    i = ((cx & 31) + (cz & 31) * 32) * 4
    off = int.from_bytes(raw[i:i + 3], "big") * 4096
    if off == 0:
        return None
    n, kind = struct.unpack(">IB", raw[off:off + 5])
    body = raw[off + 5:off + 4 + n]
    return nbt.plain(nbt.read(zlib.decompress(body) if kind == 2 else body))


def unpack(data, size, bits):
    per = 64 // bits
    mask = (1 << bits) - 1
    out = []
    for w in data:
        w &= 0xFFFFFFFFFFFFFFFF
        for _ in range(per):
            out.append(w & mask)
            w >>= bits
    return out[:size]


def dump(chunk, min_y, height, ids):
    blocks = [0] * (height * 256)
    biomes = ["plains"] * (height * 4)
    for s in chunk.get("sections", []):
        y0 = s["Y"] * 16 - min_y
        if y0 < 0 or y0 >= height or "block_states" not in s:
            continue
        bs = s["block_states"]
        pal = []
        for p in bs["palette"]:
            name = p["Name"].replace("minecraft:", "")
            props = p.get("Properties", {})
            pal.append(ids(name, props))
        if "data" in bs:
            bits = max(4, (len(pal) - 1).bit_length())
            blocks[y0 * 256:y0 * 256 + 4096] = [pal[i] for i in unpack(bs["data"], 4096, bits)]
        elif pal[0]:
            blocks[y0 * 256:y0 * 256 + 4096] = [pal[0]] * 4096
        bm = s["biomes"]
        bp = [b.replace("minecraft:", "") for b in bm["palette"]]
        if "data" in bm:
            bits = (len(bp) - 1).bit_length()
            biomes[y0 * 4:y0 * 4 + 64] = [bp[i] for i in unpack(bm["data"], 64, bits)]
        else:
            biomes[y0 * 4:y0 * 4 + 64] = [bp[0]] * 64
    return blocks, biomes


def main():
    seed, structures, out = int(sys.argv[1]), sys.argv[2] == "1", sys.argv[3]
    origins = [tuple(int(v) for v in a.split(",")) for a in sys.argv[4:]] or [(0, 0)]
    os.makedirs(out, exist_ok=True)
    import json
    blocks_json = json.load(open(os.path.join(ROOT, ".research", "paper-reports", "gen", "reports", "blocks.json")))
    table = {}
    for name, b in blocks_json.items():
        for st in b["states"]:
            key = (name.replace("minecraft:", ""), tuple(sorted(st.get("properties", {}).items())))
            table[key] = st["id"]

    def ids(name, props):
        return table[(name, tuple(sorted(props.items())))]

    port = 26100 + os.getpid() % 500
    srv = ManagedServer("paper", port, seed=seed, level_type="normal")
    with open(os.path.join(srv.run_dir, "server.properties"), "w") as f:
        f.write("online-mode=false\nserver-port=%d\nserver-ip=127.0.0.1\nview-distance=2\nsimulation-distance=2\n"
                "level-seed=%d\nlevel-type=minecraft\\:normal\ngenerate-structures=%s\nspawn-protection=0\n"
                % (port, seed, "true" if structures else "false"))
    srv.start()
    try:
        srv.send_console("tick freeze")
        srv.send_console("gamerule randomTickSpeed 0")
        srv.send_console("gamerule doMobSpawning false")
        for cx, cz in origins:
            for dim, (key, _, _) in DIMS.items():
                srv.send_console("execute in %s run forceload add %d %d %d %d"
                                 % (key, cx * 16, cz * 16, cx * 16 + 255, cz * 16 + 255))
        deadline = time.time() + 600
        while time.time() < deadline:
            time.sleep(10)
            srv.save_all(30)
            time.sleep(2)
            missing = 0
            for cx, cz in origins:
                for dim in DIMS:
                    files = {}
                    for x in (0, 7, 15):
                        for z in (0, 7, 15):
                            try:
                                c = read_chunk(region_dir(srv.run_dir, dim), cx + x, cz + z, files)
                            except Exception:
                                c = None
                            missing += c is None or c.get("Status") != "minecraft:full"
            if missing == 0:
                break
        time.sleep(3)
        srv.save_all(30)
        time.sleep(3)
        for cx, cz in origins:
            for dim, (_, min_y, height) in DIMS.items():
                files, n = {}, 0
                path = os.path.join(out, "%s_%d_%d_%d_s%d.bin" % (dim, seed, cx, cz, structures))
                with open(path, "wb") as f:
                    for x in range(16):
                        for z in range(16):
                            c = read_chunk(region_dir(srv.run_dir, dim), cx + x, cz + z, files)
                            if c is None or c.get("Status") != "minecraft:full":
                                continue
                            blocks, biomes = dump(c, min_y, height, ids)
                            f.write(struct.pack(">ii", cx + x, cz + z))
                            f.write(struct.pack("<%dH" % len(blocks), *blocks))
                            for b in biomes:
                                e = b.encode()
                                f.write(struct.pack(">H", len(e)) + e)
                            n += 1
                print(path, n, "chunks")
    finally:
        srv.stop()


if __name__ == "__main__":
    main()
