"""Pure-Python Minecraft Java Edition 1.21.8 Anvil `.mca` region & NBT reader.

Reads standard 32x32 chunk `.mca` files (both `region/r.x.z.mca` and
`entities/r.x.z.mca`) written by PaperMC 1.21.8 or exported by AtomicMC,
returning exact canonical block states, biomes, heightmaps, `block_entities`
NBT, and `entities` NBT for field-by-field parity comparison.
"""

from __future__ import annotations

import gzip
import math
import os
import struct
import zlib
from typing import Any

SECTOR_BYTES = 4096
HEADER_BYTES = 8192

TAG_END = 0
TAG_BYTE = 1
TAG_SHORT = 2
TAG_INT = 3
TAG_LONG = 4
TAG_FLOAT = 5
TAG_DOUBLE = 6
TAG_BYTE_ARRAY = 7
TAG_STRING = 8
TAG_LIST = 9
TAG_COMPOUND = 10
TAG_INT_ARRAY = 11
TAG_LONG_ARRAY = 12


class _NbtCursor:
    __slots__ = ("buf", "pos", "length")

    def __init__(self, buf: bytes, pos: int = 0) -> None:
        self.buf = buf
        self.pos = pos
        self.length = len(buf)

    def read_u8(self) -> int:
        v = self.buf[self.pos]
        self.pos += 1
        return v

    def read_i8(self) -> int:
        v = struct.unpack_from(">b", self.buf, self.pos)[0]
        self.pos += 1
        return v

    def read_i16(self) -> int:
        v = struct.unpack_from(">h", self.buf, self.pos)[0]
        self.pos += 2
        return v

    def read_u16(self) -> int:
        v = struct.unpack_from(">H", self.buf, self.pos)[0]
        self.pos += 2
        return v

    def read_i32(self) -> int:
        v = struct.unpack_from(">i", self.buf, self.pos)[0]
        self.pos += 4
        return v

    def read_i64(self) -> int:
        v = struct.unpack_from(">q", self.buf, self.pos)[0]
        self.pos += 8
        return v

    def read_f32(self) -> float:
        v = struct.unpack_from(">f", self.buf, self.pos)[0]
        self.pos += 4
        return v

    def read_f64(self) -> float:
        v = struct.unpack_from(">d", self.buf, self.pos)[0]
        self.pos += 8
        return v

    def read_str(self) -> str:
        n = self.read_u16()
        s = self.buf[self.pos : self.pos + n].decode("utf-8", errors="replace")
        self.pos += n
        return s

    def read_payload(self, tag: int) -> Any:
        if tag == TAG_BYTE:
            return self.read_i8()
        if tag == TAG_SHORT:
            return self.read_i16()
        if tag == TAG_INT:
            return self.read_i32()
        if tag == TAG_LONG:
            return self.read_i64()
        if tag == TAG_FLOAT:
            return self.read_f32()
        if tag == TAG_DOUBLE:
            return self.read_f64()
        if tag == TAG_BYTE_ARRAY:
            n = self.read_i32()
            out = list(struct.unpack_from(f">{n}b", self.buf, self.pos))
            self.pos += n
            return out
        if tag == TAG_STRING:
            return self.read_str()
        if tag == TAG_LIST:
            elem_tag = self.read_u8()
            n = max(0, self.read_i32())
            return [self.read_payload(elem_tag) for _ in range(n)]
        if tag == TAG_COMPOUND:
            out_d: dict[str, Any] = {}
            while True:
                t = self.read_u8()
                if t == TAG_END:
                    break
                k = self.read_str()
                out_d[k] = self.read_payload(t)
            return out_d
        if tag == TAG_INT_ARRAY:
            n = self.read_i32()
            out = list(struct.unpack_from(f">{n}i", self.buf, self.pos))
            self.pos += n * 4
            return out
        if tag == TAG_LONG_ARRAY:
            n = self.read_i32()
            out = list(struct.unpack_from(f">{n}q", self.buf, self.pos))
            self.pos += n * 8
            return out
        raise ValueError(f"Unknown NBT tag {tag} at pos {self.pos}")


def parse_named_nbt(data: bytes) -> dict[str, Any]:
    """Parse standard file NBT (with root compound tag + root name)."""
    cur = _NbtCursor(data)
    root_tag = cur.read_u8()
    if root_tag != TAG_COMPOUND:
        raise ValueError(f"Expected root TAG_Compound(10), got {root_tag}")
    _root_name = cur.read_str()
    return cur.read_payload(TAG_COMPOUND)


def parse_network_nbt(buf: bytes, pos: int = 0) -> tuple[Any, int]:
    """Parse MC 1.20.2+ rootless network NBT (tag byte directly followed by payload)."""
    cur = _NbtCursor(buf, pos)
    tag = cur.read_u8()
    if tag == TAG_END:
        return None, cur.pos
    val = cur.read_payload(tag)
    return val, cur.pos


def canonical_palette_entry(entry: dict[str, Any]) -> str:
    name = entry.get("Name", "minecraft:air")
    if not name.startswith("minecraft:"):
        name = f"minecraft:{name}"
    props = entry.get("Properties")
    if isinstance(props, dict) and props:
        items = ",".join(f"{k}={props[k]}" for k in sorted(props.keys()))
        return f"{name}[{items}]"
    return name


def unpack_non_spanning_longs(longs: list[int], count: int, bits: int) -> list[int]:
    """Unpack MC 1.16+ non-spanning bit-packed LongArray."""
    per_long = 64 // bits
    mask = (1 << bits) - 1
    out = [0] * count
    n_longs = len(longs)
    for i in range(count):
        li = i // per_long
        if li >= n_longs:
            break
        raw = longs[li] & 0xFFFFFFFFFFFFFFFF
        off = (i % per_long) * bits
        out[i] = (raw >> off) & mask
    return out


def read_mca_chunk_raw(mca_path: str, chunk_x: int, chunk_z: int) -> dict[str, Any] | None:
    """Read and decompress a single chunk `(chunk_x, chunk_z)` from an `.mca` file."""
    if not os.path.exists(mca_path):
        return None
    with open(mca_path, "rb") as f:
        data = f.read()
    if len(data) < HEADER_BYTES:
        return None
    lx = chunk_x % 32
    lz = chunk_z % 32
    slot = lx + lz * 32
    loc = struct.unpack_from(">I", data, slot * 4)[0]
    offset_sectors = loc >> 8
    count_sectors = loc & 0xFF
    if offset_sectors == 0 or count_sectors == 0:
        return None
    byte_off = offset_sectors * SECTOR_BYTES
    if byte_off + 5 > len(data):
        return None
    length = struct.unpack_from(">I", data, byte_off)[0]
    if length < 1 or byte_off + 4 + length > len(data):
        return None
    comp = data[byte_off + 4]
    payload = data[byte_off + 5 : byte_off + 4 + length]
    if comp == 1:
        raw = gzip.decompress(payload)
    elif comp == 2:
        raw = zlib.decompress(payload)
    elif comp == 3:
        raw = payload
    else:
        raise ValueError(f"Unsupported MCA compression {comp}")
    return parse_named_nbt(raw)


def decode_chunk_blocks_from_nbt(chunk_nbt: dict[str, Any]) -> dict[tuple[int, int, int], str]:
    """Decode all non-air blocks in a chunk NBT into `(world_x, world_y, world_z) -> canonical_state`."""
    cx = int(chunk_nbt.get("xPos", 0))
    cz = int(chunk_nbt.get("zPos", 0))
    blocks: dict[tuple[int, int, int], str] = {}
    for sec in chunk_nbt.get("sections", []):
        sy = int(sec.get("Y", 0))
        bs = sec.get("block_states")
        if not isinstance(bs, dict):
            continue
        pal_raw = bs.get("palette", [])
        if not pal_raw:
            continue
        palette = [canonical_palette_entry(p) for p in pal_raw]
        base_y = sy * 16
        if len(palette) == 1:
            st = palette[0]
            if st != "minecraft:air":
                for ly in range(16):
                    for lz in range(16):
                        for lx in range(16):
                            blocks[(cx * 16 + lx, base_y + ly, cz * 16 + lz)] = st
            continue
        bits = max(4, math.ceil(math.log2(len(palette))))
        longs = bs.get("data", [])
        indices = unpack_non_spanning_longs(longs, 4096, bits)
        for i, pid in enumerate(indices):
            st = palette[pid] if pid < len(palette) else "minecraft:air"
            if st != "minecraft:air":
                ly = i >> 8
                lz = (i >> 4) & 0xF
                lx = i & 0xF
                blocks[(cx * 16 + lx, base_y + ly, cz * 16 + lz)] = st
    return blocks


def read_region_box(
    world_dir: str,
    x0: int,
    y0: int,
    z0: int,
    x1: int,
    y1: int,
    z1: int,
    dim_subdir: str = "",
) -> dict[str, Any]:
    """Read block states, block_entities, and entities inside `[x0..=x1, y0..=y1, z0..=z1]` from `.mca` files."""
    base = os.path.join(world_dir, dim_subdir) if dim_subdir else world_dir
    region_dir = os.path.join(base, "region")
    entities_dir = os.path.join(base, "entities")

    cx_min, cx_max = x0 // 16, x1 // 16
    cz_min, cz_max = z0 // 16, z1 // 16

    found_any_mca = False
    blocks_out: dict[str, str] = {}
    block_entities_out: list[dict[str, Any]] = []
    entities_out: list[dict[str, Any]] = []

    for cx in range(cx_min, cx_max + 1):
        for cz in range(cz_min, cz_max + 1):
            rx, rz = cx // 32, cz // 32
            mca_path = os.path.join(region_dir, f"r.{rx}.{rz}.mca")
            chunk_nbt = read_mca_chunk_raw(mca_path, cx, cz)
            if chunk_nbt is not None:
                found_any_mca = True
                all_b = decode_chunk_blocks_from_nbt(chunk_nbt)
                for (bx, by, bz), st in all_b.items():
                    if x0 <= bx <= x1 and y0 <= by <= y1 and z0 <= bz <= z1:
                        blocks_out[f"{bx},{by},{bz}"] = st
                for be in chunk_nbt.get("block_entities", []):
                    bx = int(be.get("x", 0))
                    by = int(be.get("y", 0))
                    bz = int(be.get("z", 0))
                    if x0 <= bx <= x1 and y0 <= by <= y1 and z0 <= bz <= z1:
                        block_entities_out.append(be)

            ent_path = os.path.join(entities_dir, f"r.{rx}.{rz}.mca")
            ent_nbt = read_mca_chunk_raw(ent_path, cx, cz)
            if ent_nbt is not None:
                for ent in ent_nbt.get("Entities", []):
                    pos = ent.get("Pos", [0.0, 0.0, 0.0])
                    if len(pos) == 3:
                        ex, ey, ez = float(pos[0]), float(pos[1]), float(pos[2])
                        if x0 <= ex <= x1 + 1 and y0 <= ey <= y1 + 1 and z0 <= ez <= z1 + 1:
                            entities_out.append(ent)

    return {
        "mca_present": found_any_mca,
        "blocks": blocks_out,
        "block_entities": block_entities_out,
        "entities": entities_out,
    }
