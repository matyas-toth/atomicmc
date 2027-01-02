"""Pure-Python Minecraft Java Edition 1.21.8 (Protocol 772) TCP Client.

Speaks identical wire protocol to BOTH PaperMC 1.21.8 and AtomicMC with zero
target-specific branches or debug hooks. Captures every clientbound event
tagged with the server tick (`tick`) for tick-precise behavioral comparison.
"""

from __future__ import annotations

import hashlib
import math
import select
import socket
import struct
import time
import uuid
import zlib
from typing import Any

from .mca_reader import parse_network_nbt, unpack_non_spanning_longs
from .registries import get_catalog, strip_ns

PROTOCOL_VERSION = 772
MC_VERSION = "1.21.8"

# Login Clientbound / Serverbound
LOGIN_SB_HELLO = 0x00
LOGIN_SB_ACK = 0x03
LOGIN_CB_DISCONNECT = 0x00
LOGIN_CB_HELLO = 0x01
LOGIN_CB_FINISHED = 0x02
LOGIN_CB_COMPRESSION = 0x03

# Configuration Clientbound / Serverbound
CFG_SB_CLIENT_INFO = 0x00
CFG_SB_FINISH = 0x03
CFG_SB_KEEP_ALIVE = 0x04
CFG_SB_KNOWN_PACKS = 0x07
CFG_CB_DISCONNECT = 0x02
CFG_CB_FINISH = 0x03
CFG_CB_KEEP_ALIVE = 0x04
CFG_CB_KNOWN_PACKS = 0x0E
CFG_CB_REGISTRY_DATA = 0x07

# Play Clientbound (verified from MC 1.21.8 packets.json)
CB_BUNDLE_DELIMITER = 0x00
CB_ADD_ENTITY = 0x01
CB_AWARD_STATS = 0x03
CB_BLOCK_CHANGED_ACK = 0x04
CB_BLOCK_ENTITY_DATA = 0x06
CB_BLOCK_UPDATE = 0x08
CB_BOSS_EVENT = 0x09
CB_CHUNK_BATCH_FINISHED = 0x0B
CB_COMMAND_SUGGESTIONS = 0x0F
CB_CONTAINER_CLOSE = 0x11
CB_CONTAINER_SET_CONTENT = 0x12
CB_CONTAINER_SET_DATA = 0x13
CB_CONTAINER_SET_SLOT = 0x14
CB_DAMAGE_EVENT = 0x19
CB_DISGUISED_CHAT = 0x1D
CB_PLAYER_ABILITIES = 0x39
CB_PLAYER_CHAT = 0x3A
CB_ENTITY_EVENT = 0x1E
CB_ENTITY_POSITION_SYNC = 0x1F
CB_EXPLODE = 0x20
CB_GAME_EVENT = 0x22
CB_HURT_ANIMATION = 0x24
CB_KEEP_ALIVE = 0x26
CB_LEVEL_CHUNK_WITH_LIGHT = 0x27
CB_LEVEL_EVENT = 0x28
CB_LEVEL_PARTICLES = 0x29
CB_LOGIN = 0x2B
CB_MAP_ITEM_DATA = 0x2C
CB_MERCHANT_OFFERS = 0x2D
CB_MOVE_ENTITY_POS = 0x2E
CB_MOVE_ENTITY_POS_ROT = 0x2F
CB_OPEN_SCREEN = 0x34
CB_PLAYER_POSITION = 0x41
CB_REMOVE_ENTITIES = 0x46
CB_REMOVE_MOB_EFFECT = 0x47
CB_RESPAWN = 0x4B
CB_SECTION_BLOCKS_UPDATE = 0x4D
CB_SET_CHUNK_CACHE_RADIUS = 0x58
CB_SET_CURSOR_ITEM = 0x59
CB_SET_ENTITY_DATA = 0x5C
CB_SET_ENTITY_MOTION = 0x5E
CB_SET_EXPERIENCE = 0x60
CB_SET_HELD_SLOT = 0x62
CB_SET_HEALTH = 0x61
CB_SET_PASSENGERS = 0x64
CB_SET_TIME = 0x6A
CB_SOUND_ENTITY = 0x6D
CB_SOUND = 0x6E
CB_SYSTEM_CHAT = 0x72
CB_TAG_QUERY = 0x74
CB_TELEPORT_ENTITY = 0x76
CB_TICKING_STATE = 0x78
CB_TICKING_STEP = 0x79
CB_UPDATE_ATTRIBUTES = 0x7C
CB_UPDATE_MOB_EFFECT = 0x7D

# Play Serverbound (verified from MC 1.21.8 packets.json)
SB_ACCEPT_TELEPORTATION = 0x00
SB_CHAT_COMMAND = 0x06
SB_CHAT = 0x08
SB_CHUNK_BATCH_RECEIVED = 0x0A
SB_CLIENT_COMMAND = 0x0B
SB_PLAYER_LOADED = 0x2B
SB_CLIENT_TICK_END = 0x0C
SB_BLOCK_ENTITY_TAG_QUERY = 0x01
SB_COMMAND_SUGGESTION = 0x0E
SB_ENTITY_TAG_QUERY = 0x18
SB_SET_COMMAND_BLOCK = 0x35
SB_SET_COMMAND_MINECART = 0x36
SB_PICK_FROM_BLOCK = 0x23
SB_PICK_FROM_ENTITY = 0x24
SB_TELEPORT_TO_ENTITY = 0x3D
SB_BUNDLE_ITEM_SELECTED = 0x02
SB_CONTAINER_BUTTON_CLICK = 0x10
SB_CONTAINER_CLICK = 0x11
SB_CONTAINER_CLOSE = 0x12
SB_EDIT_BOOK = 0x17
SB_INTERACT = 0x19
SB_KEEP_ALIVE = 0x1B
SB_MOVE_PLAYER_POS = 0x1D
SB_MOVE_PLAYER_POS_ROT = 0x1E
SB_MOVE_PLAYER_ROT = 0x1F
SB_MOVE_PLAYER_STATUS_ONLY = 0x20
SB_MOVE_VEHICLE = 0x21
SB_PLAYER_ABILITIES = 0x27
SB_PLAYER_ACTION = 0x28
SB_PLAYER_COMMAND = 0x29
SB_PLAYER_INPUT = 0x2A
SB_RENAME_ITEM = 0x2F
SB_SELECT_TRADE = 0x32
SB_SET_BEACON = 0x33
SB_SET_CARRIED_ITEM = 0x34
SB_USE_ITEM_ON = 0x3F
SB_USE_ITEM = 0x40


def offline_uuid(username: str) -> uuid.UUID:
    raw = bytearray(hashlib.md5(f"OfflinePlayer:{username}".encode("utf-8")).digest())
    raw[6] = (raw[6] & 0x0F) | 0x30
    raw[8] = (raw[8] & 0x3F) | 0x80
    return uuid.UUID(bytes=bytes(raw))


def pack_varint(val: int) -> bytes:
    u = val & 0xFFFFFFFF
    out = bytearray()
    while True:
        b = u & 0x7F
        u >>= 7
        if u:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def pack_str(s: str) -> bytes:
    b = s.encode("utf-8")
    return pack_varint(len(b)) + b


def pack_block_pos(x: int, y: int, z: int) -> bytes:
    v = ((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)
    return struct.pack(">Q", v)


def unpack_block_pos(val: int) -> tuple[int, int, int]:
    x = val >> 38
    if x >= (1 << 25):
        x -= 1 << 26
    z = (val >> 12) & 0x3FFFFFF
    if z >= (1 << 25):
        z -= 1 << 26
    y = val & 0xFFF
    if y >= (1 << 11):
        y -= 1 << 12
    return (x, y, z)


class PacketReader:
    __slots__ = ("buf", "pos", "length")

    def __init__(self, buf: bytes, pos: int = 0) -> None:
        self.buf = buf
        self.pos = pos
        self.length = len(buf)

    def remaining(self) -> int:
        return self.length - self.pos

    def read_bytes(self, n: int) -> bytes:
        if self.pos + n > self.length:
            raise EOFError("short packet")
        out = self.buf[self.pos : self.pos + n]
        self.pos += n
        return out

    def read_u8(self) -> int:
        v = self.buf[self.pos]
        self.pos += 1
        return v

    def read_i8(self) -> int:
        v = struct.unpack_from(">b", self.buf, self.pos)[0]
        self.pos += 1
        return v

    def read_bool(self) -> bool:
        return self.read_u8() != 0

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

    def read_u64(self) -> int:
        v = struct.unpack_from(">Q", self.buf, self.pos)[0]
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

    def read_varint(self) -> int:
        res = 0
        shift = 0
        while True:
            b = self.read_u8()
            res |= (b & 0x7F) << shift
            if not (b & 0x80):
                break
            shift += 7
            if shift >= 35:
                raise ValueError("VarInt too big")
        if res >= (1 << 31):
            res -= 1 << 32
        return res

    def read_varlong(self) -> int:
        res = 0
        shift = 0
        while True:
            b = self.read_u8()
            res |= (b & 0x7F) << shift
            if not (b & 0x80):
                break
            shift += 7
            if shift >= 70:
                raise ValueError("VarLong too big")
        if res >= (1 << 63):
            res -= 1 << 64
        return res

    def read_str(self) -> str:
        n = max(0, self.read_varint())
        return self.read_bytes(n).decode("utf-8", errors="replace")

    def read_uuid(self) -> str:
        return str(uuid.UUID(bytes=self.read_bytes(16)))

    def read_block_pos(self) -> tuple[int, int, int]:
        return unpack_block_pos(self.read_u64())

    def read_nbt(self) -> Any:
        val, new_pos = parse_network_nbt(self.buf, self.pos)
        self.pos = new_pos
        return val


def nbt_text_to_plain(val: Any) -> str:
    """Flatten MC 1.21.8 NBT Text Component into clean plain text."""
    if val is None:
        return ""
    if isinstance(val, str):
        return val
    if isinstance(val, (int, float, bool)):
        return str(val)
    if isinstance(val, list):
        return "".join(nbt_text_to_plain(x) for x in val)
    if isinstance(val, dict):
        parts: list[str] = []
        if "" in val:
            parts.append(nbt_text_to_plain(val[""]))
        if "text" in val:
            parts.append(str(val["text"]))
        if "translate" in val:
            tkey = str(val["translate"])
            args = [nbt_text_to_plain(w) for w in val.get("with", [])]
            if args:
                parts.append(f"{tkey}({', '.join(args)})")
            else:
                parts.append(tkey)
        if "extra" in val and isinstance(val["extra"], list):
            for ex in val["extra"]:
                parts.append(nbt_text_to_plain(ex))
        return "".join(parts)
    return str(val)


def styles(val: Any) -> list[Any]:
    """Colours, hover texts and clicks of a component: `[plain text, {what: value}]` for every part that has any."""
    out: list[Any] = []

    def clean(v: Any) -> Any:
        if isinstance(v, dict):
            if "text" in v or "translate" in v:
                return nbt_text_to_plain(v)
            return {k: clean(v[k]) for k in sorted(v)}
        if isinstance(v, (list, tuple, bytes, bytearray)):
            return [clean(x) for x in v]
        return v

    def walk(v: Any) -> None:
        if isinstance(v, (list, tuple)):
            for x in v:
                walk(x)
        elif isinstance(v, dict):
            own = {k: clean(x) for k, x in v.items() if k not in ("", "text", "translate", "with", "extra", "type")}
            if own:
                out.append([nbt_text_to_plain(v), {k: own[k] for k in sorted(own)}])
            for k in ("", "with", "extra"):
                if k in v:
                    walk(v[k])

    walk(val)
    return out


STAT_TYPES = ("mined", "crafted", "used", "broken", "picked_up", "dropped", "killed", "killed_by", "custom")
CUSTOM_STATS = """
leave_game play_time total_world_time time_since_death time_since_rest sneak_time
walk_one_cm crouch_one_cm sprint_one_cm walk_on_water_one_cm fall_one_cm climb_one_cm
fly_one_cm walk_under_water_one_cm minecart_one_cm boat_one_cm pig_one_cm happy_ghast_one_cm
horse_one_cm aviate_one_cm swim_one_cm strider_one_cm jump drop
damage_dealt damage_dealt_absorbed damage_dealt_resisted damage_taken damage_blocked_by_shield damage_absorbed
damage_resisted deaths mob_kills animals_bred player_kills fish_caught
talked_to_villager traded_with_villager eat_cake_slice fill_cauldron use_cauldron clean_armor
clean_banner clean_shulker_box interact_with_brewingstand interact_with_beacon inspect_dropper inspect_hopper
inspect_dispenser play_noteblock tune_noteblock pot_flower trigger_trapped_chest open_enderchest
enchant_item play_record interact_with_furnace interact_with_crafting_table open_chest sleep_in_bed
open_shulker_box open_barrel interact_with_blast_furnace interact_with_smoker interact_with_lectern interact_with_campfire
interact_with_cartography_table interact_with_loom interact_with_stonecutter bell_ring raid_trigger raid_win
interact_with_anvil interact_with_grindstone target_hit interact_with_smithing_table
""".split()


def read_slot(r: PacketReader) -> dict[str, Any] | None:
    """Decode MC 1.21.8 wire Slot with data components into canonical JSON dict."""
    cat = get_catalog()
    count = r.read_varint()
    if count <= 0:
        return None
    item_id = r.read_varint()
    add_n = max(0, r.read_varint())
    rem_n = max(0, r.read_varint())

    components: dict[str, Any] = {}
    parsed_all = True
    for _ in range(add_n):
        cid = r.read_varint()
        cname = cat.component_by_id.get(cid, f"comp_{cid}")
        if cid in (1, 2, 3, 16, 27, 37, 39, 54):  # VarInt components
            components[cname] = r.read_varint()
        elif cid == 4:  # unbreakable (empty)
            components[cname] = True
        elif cid in (5, 6):  # custom_name, item_name (NBT text)
            components[cname] = nbt_text_to_plain(r.read_nbt())
        elif cid in (7, 31):  # item_model, tooltip_style (Identifier)
            components[cname] = r.read_str()
        elif cid == 8:  # lore (List[NBT text])
            ln = max(0, r.read_varint())
            components[cname] = [nbt_text_to_plain(r.read_nbt()) for _ in range(ln)]
        elif cid == 9:  # rarity (VarInt)
            components[cname] = r.read_varint()
        elif cid in (10, 34):  # enchantments, stored_enchantments
            en = max(0, r.read_varint())
            emap: dict[str, int] = {}
            for _ in range(en):
                eid = r.read_varint()
                lvl = r.read_varint()
                emap[cat.enchants_by_id.get(eid, f"ench_{eid}")] = lvl
            components[cname] = emap
        elif cid == 18:  # enchantment_glint_override (bool)
            components[cname] = r.read_bool()
        elif cid in (0, 49, 50, 51):  # NBT compound components
            components[cname] = r.read_nbt()
        elif cid in (35, 36):  # dyed_color, map_color (i32)
            components[cname] = r.read_i32()
        elif cid == 42:  # potion_contents
            pot: dict[str, Any] = {}
            if r.read_bool():
                pot["potion_id"] = r.read_varint()
            if r.read_bool():
                pot["custom_color"] = r.read_i32()
            ce_n = max(0, r.read_varint())
            ce_list = []
            for _ in range(ce_n):
                eid = r.read_varint()
                amp = r.read_varint()
                dur = r.read_varint()
                amb = r.read_bool()
                part = r.read_bool()
                icon = r.read_bool()
                has_hidden = r.read_bool()
                if has_hidden:
                    parsed_all = False
                    break
                ce_list.append({"effect": cat.effect_name(eid), "amp": amp, "dur": dur})
            if ce_list:
                pot["custom_effects"] = ce_list
            if r.read_bool():
                pot["custom_name"] = r.read_str()
            components[cname] = pot
            if not parsed_all:
                break
        elif cid in (41, 66):  # bundle_contents, container (List[Slot])
            sn = max(0, r.read_varint())
            sub = [read_slot(r) for _ in range(sn)]
            components[cname] = sub
        elif cid == 45:  # writable_book_content
            pn = max(0, r.read_varint())
            pages = []
            for _ in range(pn):
                raw = r.read_str()
                if r.read_bool():
                    _filt = r.read_str()
                pages.append(raw)
            components[cname] = pages
        elif cid == 46:  # written_book_content
            title = r.read_str()
            if r.read_bool():
                _ft = r.read_str()
            author = r.read_str()
            gen = r.read_varint()
            pn = max(0, r.read_varint())
            pages = []
            for _ in range(pn):
                raw = nbt_text_to_plain(r.read_nbt())
                if r.read_bool():
                    _fp = r.read_nbt()
                pages.append(raw)
            resolved = r.read_bool()
            components[cname] = {
                "title": title,
                "author": author,
                "generation": gen,
                "pages": pages,
                "resolved": resolved,
            }
        elif cid == 20:  # food
            nut = r.read_varint()
            sat = r.read_f32()
            always = r.read_bool()
            components[cname] = {"nutrition": nut, "saturation": round(sat, 4), "can_always_eat": always}
        elif cid in (17, 19, 30):  # empty components (creative_slot_lock, intangible, glider)
            components[cname] = True
        elif cid == 43:  # potion_duration_scale (f32)
            components[cname] = round(r.read_f32(), 4)
        else:
            # Unknown complex component — abort remaining parse of this slot cleanly
            components[cname] = "<unparsed_component>"
            parsed_all = False
            break

    removed: list[str] = []
    if parsed_all:
        for _ in range(rem_n):
            rid = r.read_varint()
            removed.append(cat.component_by_id.get(rid, f"comp_{rid}"))

    out: dict[str, Any] = {
        "item": f"minecraft:{cat.item_name(item_id)}",
        "count": count,
    }
    if components:
        out["components"] = components
    if removed:
        out["removed_components"] = sorted(removed)
    return out


def _read_paletted_container(
    r: PacketReader, count: int, direct_bits: int, max_indirect_bits: int
) -> list[int]:
    """Decode MC 1.21.5+ / 1.21.8 (Protocol 772) PalettedContainer (no data_array length prefix)."""
    bpe = r.read_u8()
    if bpe == 0:
        val = r.read_varint()
        return [val] * count
    if bpe <= max_indirect_bits:
        pal_len = max(0, r.read_varint())
        palette = [r.read_varint() for _ in range(pal_len)]
        per_long = 64 // bpe
        longs_len = (count + per_long - 1) // per_long
        longs = [r.read_i64() for _ in range(longs_len)]
        indices = unpack_non_spanning_longs(longs, count, bpe)
        return [palette[idx] if idx < len(palette) else 0 for idx in indices]
    else:
        per_long = 64 // direct_bits
        longs_len = (count + per_long - 1) // per_long
        longs = [r.read_i64() for _ in range(longs_len)]
        return unpack_non_spanning_longs(longs, count, direct_bits)


def decode_chunk_packet(
    payload: bytes, num_sections: int, min_y: int
) -> dict[str, Any]:
    """Decode `LEVEL_CHUNK_WITH_LIGHT (0x27)` into chunk coords, heightmaps, block states & biomes."""
    r = PacketReader(payload)
    cx = r.read_i32()
    cz = r.read_i32()

    # MC 1.21.5+ Heightmaps: Prefixed Array of (type: VarInt, data: Prefixed LongArray)
    hm_count = max(0, r.read_varint())
    heightmaps_raw: dict[int, list[int]] = {}
    for _ in range(hm_count):
        hm_type = r.read_varint()
        arr_len = max(0, r.read_varint())
        heightmaps_raw[hm_type] = [r.read_i64() for _ in range(arr_len)]

    data_len = max(0, r.read_varint())
    sec_bytes = r.read_bytes(data_len)
    sr = PacketReader(sec_bytes)

    sections_blocks: list[list[int]] = []
    sections_biomes: list[list[int]] = []
    for _ in range(num_sections):
        if sr.remaining() < 4:
            break
        _non_air = sr.read_i16()
        b_states = _read_paletted_container(sr, 4096, 15, 8)
        biomes = _read_paletted_container(sr, 64, 6, 3)
        sections_blocks.append(b_states)
        sections_biomes.append(biomes)

    # Decode WORLD_SURFACE (1) or MOTION_BLOCKING (4) heightmap (9 bits per column for 384 height, 8 for 256)
    hm_bits = 9 if num_sections >= 24 else 8
    heightmaps: dict[str, list[int]] = {}
    hm_names = {1: "WORLD_SURFACE", 4: "MOTION_BLOCKING", 5: "MOTION_BLOCKING_NO_LEAVES"}
    for htype, longs in heightmaps_raw.items():
        if htype in hm_names and longs:
            vals = unpack_non_spanning_longs(longs, 256, hm_bits)
            heightmaps[hm_names[htype]] = [v + min_y for v in vals]

    return {
        "chunk_x": cx,
        "chunk_z": cz,
        "min_y": min_y,
        "num_sections": len(sections_blocks),
        "sections_blocks": sections_blocks,
        "sections_biomes": sections_biomes,
        "heightmaps": heightmaps,
    }


def decode_chunk_light(payload: bytes) -> dict[str, dict[int, bytes | None]]:
    """Light layers of `LEVEL_CHUNK_WITH_LIGHT` by index (0 is below the world): 2048 bytes, `None` for an
    empty one; layers the packet does not mention are left out."""
    r = PacketReader(payload)
    r.read_bytes(8)
    for _ in range(r.read_varint()):
        r.read_varint()
        r.read_bytes(8 * r.read_varint())
    r.read_bytes(r.read_varint())
    for _ in range(r.read_varint()):
        r.read_bytes(3)
        r.read_varint()
        r.read_nbt()

    def bits() -> list[int]:
        longs = [r.read_i64() & 0xFFFFFFFFFFFFFFFF for _ in range(r.read_varint())]
        return [i * 64 + b for i, v in enumerate(longs) for b in range(64) if v >> b & 1]

    sky, block, no_sky, no_block = bits(), bits(), bits(), bits()
    out: dict[str, dict[int, bytes | None]] = {"sky": dict.fromkeys(no_sky), "block": dict.fromkeys(no_block)}
    for name, layers in (("sky", sky), ("block", block)):
        n = r.read_varint()
        assert n == len(layers)
        for i in layers:
            out[name][i] = bytes(r.read_bytes(r.read_varint()))
    return out


class LazyChunk(dict):
    """A decoded `LEVEL_CHUNK_WITH_LIGHT` that is parsed on first access.

    Chunk palettes are unpacked in pure Python, which is expensive; most received chunks are
    never inspected, so decoding is deferred until a key is read. The decoded mapping is
    identical to `decode_chunk_packet`'s result for every target.
    """

    __slots__ = ("_payload", "_num_sections", "_min_y", "raw")

    def __init__(self, payload: bytes, num_sections: int, min_y: int) -> None:
        super().__init__()
        self._payload: bytes | None = bytes(payload)
        self.raw = self._payload
        self._num_sections = num_sections
        self._min_y = min_y

    def _ensure(self) -> None:
        if self._payload is not None:
            payload, self._payload = self._payload, None
            dict.update(self, decode_chunk_packet(payload, self._num_sections, self._min_y))

    def __getitem__(self, key):
        self._ensure()
        return dict.__getitem__(self, key)

    def get(self, key, default=None):
        self._ensure()
        return dict.get(self, key, default)

    def __contains__(self, key) -> bool:
        self._ensure()
        return dict.__contains__(self, key)

    def __iter__(self):
        self._ensure()
        return dict.__iter__(self)

    def __len__(self) -> int:
        self._ensure()
        return dict.__len__(self)

    def keys(self):
        self._ensure()
        return dict.keys(self)

    def values(self):
        self._ensure()
        return dict.values(self)

    def items(self):
        self._ensure()
        return dict.items(self)

    def __repr__(self) -> str:
        self._ensure()
        return dict.__repr__(self)


class ProtocolClient:
    """Synchronous MC 1.21.8 Protocol 772 client for deterministic parity testing."""

    def __init__(self, sock: socket.socket, username: str) -> None:
        self.sock = sock
        self.username = username
        self.uuid = offline_uuid(username)
        self.virtual_host: str = "localhost"
        self.host: str = "127.0.0.1"
        self.port: int = 25565
        self.compression: int | None = None
        self._rx_buf = bytearray()

        # Live client state
        self.entity_id: int = 0
        self.dimension: str = "minecraft:overworld"
        self.view_distance: int = 0
        self.game_events: dict[int, float] = {}
        self.min_y: int = -64
        self.num_sections: int = 24
        self.x: float = 0.0
        self.y: float = 64.0
        self.z: float = 0.0
        self.yaw: float = 0.0
        self.pitch: float = 0.0
        self.health: float = 20.0
        self.food: int = 20
        self.saturation: float = 5.0
        self.xp_bar: float = 0.0
        self.xp_level: int = 0
        self.xp_total: int = 0
        self.server_tick: int = 0
        self.world_age: int = 0
        self.tick_frozen: bool = False
        self.tick_rate: float = 20.0

        # Containers & state
        self.player_inventory: list[dict[str, Any] | None] = [None] * 46
        self.open_window_id: int = 0
        self.open_window_type: int | None = None
        self.open_window_title: str = ""
        self.open_window_slots: list[dict[str, Any] | None] = []
        self.cursor: dict[str, Any] | None = None
        # Every window counts its own states; clicks name the one they were made in.
        self.state_ids: dict[int, int] = {}
        self.container_properties: dict[int, int] = {}

        # Tracked world/entity state
        self.chunks: dict[tuple[int, int], dict[str, Any]] = {}
        self.blocks_seen: dict[tuple[int, int, int], str] = {}
        self.entities: dict[int, dict[str, Any]] = {}
        self.active_effects: dict[str, dict[str, Any]] = {}
        self.attributes: dict[str, dict[str, Any]] = {}

        # Ordered event log (cleared at scenario start / phase boundaries)
        self._announce_loaded = False
        self.events: list[dict[str, Any]] = []
        self.chat_log: list[str] = []
        # The same messages with everything that is not plain text (see `styles`).
        self.chat_styles: list[list[Any]] = []
        self.chat_types: list[str] = []
        # Counters as the server last told them, `type:name`.
        self.stats: dict[str, int] = {}
        self.held_slot = 0
        self.abilities = 0
        self.touched_rules: set[str] = set()
        self._seq: int = 1
        self._closed: bool = False

    @property
    def pos(self) -> tuple[float, float, float]:
        return (self.x, self.y, self.z)

    def close(self) -> None:
        if not self._closed:
            self._closed = True
            try:
                self.sock.close()
            except OSError:
                pass

    def next_seq(self) -> int:
        s = self._seq
        self._seq += 1
        return s

    def _send_packet(self, pid: int, body: bytes = b"") -> None:
        inner = pack_varint(pid) + body
        if self.compression is not None:
            if len(inner) >= self.compression:
                comp = zlib.compress(inner)
                frame_body = pack_varint(len(inner)) + comp
            else:
                frame_body = pack_varint(0) + inner
        else:
            frame_body = inner
        self.sock.sendall(pack_varint(len(frame_body)) + frame_body)

    def _try_pop_packet(self) -> tuple[int, bytes] | None:
        # Try decode frame length varint
        buf = self._rx_buf
        n = len(buf)
        if n == 0:
            return None
        frame_len = 0
        shift = 0
        pos = 0
        while True:
            if pos >= n:
                return None
            b = buf[pos]
            pos += 1
            frame_len |= (b & 0x7F) << shift
            if not (b & 0x80):
                break
            shift += 7
            if shift >= 35:
                raise ValueError("Invalid frame VarInt")
        if n < pos + frame_len:
            return None
        raw = bytes(buf[pos : pos + frame_len])
        del buf[: pos + frame_len]

        if self.compression is not None:
            r = PacketReader(raw)
            uncomp_len = r.read_varint()
            rem = raw[r.pos :]
            if uncomp_len > 0:
                raw = zlib.decompress(rem)
            else:
                raw = rem

        pr = PacketReader(raw)
        pid = pr.read_varint()
        return pid, raw[pr.pos :]

    def _recv_packet(self, timeout: float = 10.0) -> tuple[int, bytes] | None:
        pkt = self._try_pop_packet()
        if pkt is not None:
            return pkt
        deadline = time.monotonic() + timeout
        while True:
            rem = deadline - time.monotonic()
            if rem <= 0:
                return None
            rlist, _, _ = select.select([self.sock], [], [], min(rem, 0.05))
            if not rlist:
                continue
            chunk = self.sock.recv(65536)
            if not chunk:
                self._closed = True
                raise ConnectionError("Server closed connection")
            self._rx_buf.extend(chunk)
            pkt = self._try_pop_packet()
            if pkt is not None:
                return pkt

    @classmethod
    def connect(
        cls,
        host: str,
        port: int,
        username: str = "OracleA",
        virtual_host: str | None = None,
        view_distance: int = 4,
        timeout: float = 15.0,
    ) -> "ProtocolClient":
        sock = socket.create_connection((host, port), timeout=timeout)
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        client = cls(sock, username)
        client.host = host
        client.port = port

        # 1. Handshake + Login Start
        vhost = virtual_host or host
        client.virtual_host = vhost
        hs_body = (
            pack_varint(PROTOCOL_VERSION)
            + pack_str(vhost)
            + struct.pack(">H", port)
            + pack_varint(2)
        )
        client._send_packet(0x00, hs_body)
        login_body = pack_str(username) + client.uuid.bytes
        client._send_packet(LOGIN_SB_HELLO, login_body)

        # 2. Login loop
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            pkt = client._recv_packet(timeout=max(0.1, deadline - time.monotonic()))
            if pkt is None:
                raise TimeoutError("Timed out in Login")
            pid, payload = pkt
            if pid == LOGIN_CB_COMPRESSION:
                thresh = PacketReader(payload).read_varint()
                client.compression = thresh if thresh >= 0 else None
            elif pid == LOGIN_CB_FINISHED:
                client._send_packet(LOGIN_SB_ACK)
                # Client Information in Config state
                ci = (
                    pack_str("en_us")
                    + struct.pack(">b", view_distance)
                    + pack_varint(0)
                    + b"\x01"
                    + b"\x7f"
                    + pack_varint(1)
                    + b"\x00\x01"
                    + pack_varint(0)
                )
                client._send_packet(CFG_SB_CLIENT_INFO, ci)
                break
            elif pid == LOGIN_CB_DISCONNECT:
                raise ConnectionError(f"Login disconnect: {payload!r}")

        # 3. Configuration loop
        while time.monotonic() < deadline:
            pkt = client._recv_packet(timeout=max(0.1, deadline - time.monotonic()))
            if pkt is None:
                raise TimeoutError("Timed out in Configuration")
            pid, payload = pkt
            if pid == CFG_CB_KNOWN_PACKS:
                kp = (
                    pack_varint(1)
                    + pack_str("minecraft")
                    + pack_str("core")
                    + pack_str(MC_VERSION)
                )
                client._send_packet(CFG_SB_KNOWN_PACKS, kp)
            elif pid == CFG_CB_REGISTRY_DATA:
                r = PacketReader(payload)
                if r.read_str() == "minecraft:chat_type":
                    client.chat_types = []
                    for _ in range(r.read_varint()):
                        client.chat_types.append(r.read_str())
                        if r.read_bool():
                            r.read_nbt()
            elif pid == CFG_CB_KEEP_ALIVE:
                ka_id = PacketReader(payload).read_i64()
                client._send_packet(CFG_SB_KEEP_ALIVE, struct.pack(">q", ka_id))
            elif pid == CFG_CB_FINISH:
                client._send_packet(CFG_SB_FINISH)
                break
            elif pid == CFG_CB_DISCONNECT:
                raise ConnectionError(f"Config disconnect: {payload!r}")

        # 4. Wait until Play LOGIN + initial PLAYER_POSITION + first chunk arrive
        got_login = False
        got_pos = False
        while time.monotonic() < deadline:
            pkt = client._recv_packet(timeout=0.5)
            if pkt is None:
                if got_login and got_pos:
                    break
                continue
            pid, payload = pkt
            client._handle_play_packet(pid, payload)
            if pid == CB_LOGIN:
                got_login = True
            elif pid == CB_PLAYER_POSITION:
                got_pos = True
            if got_login and got_pos and len(client.chunks) >= 1:
                break
        if not got_login:
            raise TimeoutError("Never received Play LOGIN packet")
        client.drain(0.2)
        return client

    def clear_capture(self) -> None:
        self.events.clear()
        self.chat_log.clear()
        self.chat_styles.clear()

    def drain(self, duration: float = 0.15) -> int:
        """Read & process all incoming packets for `duration` seconds."""
        count = 0
        deadline = time.monotonic() + duration
        while True:
            rem = deadline - time.monotonic()
            if rem <= 0:
                break
            pkt = self._recv_packet(timeout=rem)
            if pkt is None:
                break
            self._handle_play_packet(pkt[0], pkt[1])
            count += 1
        return count

    def drain_until(self, predicate, timeout: float = 2.0) -> bool:
        """Drain packets until `predicate(self)` becomes True or `timeout` expires."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if predicate(self):
                return True
            pkt = self._recv_packet(timeout=min(0.05, max(0.005, deadline - time.monotonic())))
            if pkt is not None:
                self._handle_play_packet(pkt[0], pkt[1])
        return bool(predicate(self))

    def _emit(self, ev_type: str, **fields: Any) -> None:
        ev = {"tick": self.server_tick, "type": ev_type}
        ev.update(fields)
        self.events.append(ev)

    # Set by `packet_view.View` to record what this client is told.
    packet_tap = None

    def _handle_play_packet(self, pid: int, payload: bytes) -> None:
        if self.packet_tap is not None:
            self.packet_tap.add(pid, payload)
        cat = get_catalog()
        try:
            if pid == CB_BUNDLE_DELIMITER:
                return
            elif pid == CB_KEEP_ALIVE:
                ka_id = PacketReader(payload).read_i64()
                self._send_packet(SB_KEEP_ALIVE, struct.pack(">q", ka_id))
            elif pid == CB_CHUNK_BATCH_FINISHED:
                self._send_packet(SB_CHUNK_BATCH_RECEIVED, struct.pack(">f", 20.0))
            elif pid == CB_GAME_EVENT:
                event, value = struct.unpack(">Bf", payload)
                self.game_events[event] = value
            elif pid == CB_SET_CHUNK_CACHE_RADIUS:
                self.view_distance = PacketReader(payload).read_varint()
            elif pid == CB_LOGIN:
                r = PacketReader(payload)
                self.entity_id = r.read_i32()
                _hardcore = r.read_bool()
                dim_cnt = max(0, r.read_varint())
                for _ in range(dim_cnt):
                    r.read_str()
                _max_players = r.read_varint()
                self.view_distance = r.read_varint()
                _sd = r.read_varint()
                _rdi = r.read_bool()
                _ers = r.read_bool()
                _dlc = r.read_bool()
                _dim_type = r.read_varint()
                self.dimension = r.read_str()
                self._update_dim_bounds()
                self._emit("login", dimension=self.dimension)
                self._announce_loaded = True
            elif pid == CB_RESPAWN:
                r = PacketReader(payload)
                _dim_type = r.read_varint()
                self.dimension = r.read_str()
                self._update_dim_bounds()
                self._emit("respawn", dimension=self.dimension)
                self._announce_loaded = True
            elif pid == CB_PLAYER_POSITION:
                r = PacketReader(payload)
                tp_id = r.read_varint()
                x = r.read_f64()
                y = r.read_f64()
                z = r.read_f64()
                vx = r.read_f64()
                vy = r.read_f64()
                vz = r.read_f64()
                yaw = r.read_f32()
                pitch = r.read_f32()
                flags = r.read_i32()
                self.x = self.x + x if (flags & 0x01) else x
                self.y = self.y + y if (flags & 0x02) else y
                self.z = self.z + z if (flags & 0x04) else z
                self.yaw = self.yaw + yaw if (flags & 0x08) else yaw
                self.pitch = self.pitch + pitch if (flags & 0x10) else pitch
                self._send_packet(SB_ACCEPT_TELEPORTATION, pack_varint(tp_id))
                if self._announce_loaded:
                    # A vanilla client reports its level as ready; until then the server ignores
                    # the player's actions and protects it from damage.
                    self._announce_loaded = False
                    self._send_packet(SB_PLAYER_LOADED, b"")
                self._emit(
                    "player_position",
                    x=round(self.x, 6),
                    y=round(self.y, 6),
                    z=round(self.z, 6),
                    vx=round(vx, 6),
                    vy=round(vy, 6),
                    vz=round(vz, 6),
                    yaw=round(self.yaw, 4),
                    pitch=round(self.pitch, 4),
                )
            elif pid == CB_SET_TIME:
                r = PacketReader(payload)
                self.world_age = r.read_i64()
                _tod = r.read_i64()
            elif pid == CB_TICKING_STATE:
                r = PacketReader(payload)
                self.tick_rate = r.read_f32()
                self.tick_frozen = r.read_bool()
                self._emit("ticking_state", tick_rate=self.tick_rate, frozen=self.tick_frozen)
            elif pid == CB_TICKING_STEP:
                r = PacketReader(payload)
                steps = r.read_varint()
                self._emit("ticking_step", steps=steps)
            elif pid == CB_BLOCK_UPDATE:
                r = PacketReader(payload)
                bx, by, bz = r.read_block_pos()
                st_id = r.read_varint()
                st_name = cat.state_name(st_id)
                self.blocks_seen[(bx, by, bz)] = st_name
                self._emit("block_update", pos=[bx, by, bz], state=st_name)
            elif pid == CB_SECTION_BLOCKS_UPDATE:
                r = PacketReader(payload)
                sec = r.read_i64()
                sx = sec >> 42
                if sx >= (1 << 21):
                    sx -= 1 << 22
                sz = (sec >> 20) & 0x3FFFFF
                if sz >= (1 << 21):
                    sz -= 1 << 22
                sy = sec & 0xFFFFF
                if sy >= (1 << 19):
                    sy -= 1 << 20
                cnt = max(0, r.read_varint())
                for _ in range(cnt):
                    packed = r.read_varlong()
                    st_id = packed >> 12
                    local = packed & 0xFFF
                    lx = (local >> 8) & 0xF
                    lz = (local >> 4) & 0xF
                    ly = local & 0xF
                    bx, by, bz = sx * 16 + lx, sy * 16 + ly, sz * 16 + lz
                    st_name = cat.state_name(st_id)
                    self.blocks_seen[(bx, by, bz)] = st_name
                    self._emit("block_update", pos=[bx, by, bz], state=st_name)
            elif pid == CB_AWARD_STATS:
                r = PacketReader(payload)
                for _ in range(r.read_varint()):
                    kind, value, n = r.read_varint(), r.read_varint(), r.read_varint()
                    named = {0: lambda v: strip_ns(cat.blocks_by_id[v]["name"]), 6: cat.entity_name, 7: cat.entity_name, 8: CUSTOM_STATS.__getitem__}
                    self.stats[f"{STAT_TYPES[kind]}:{named.get(kind, cat.item_name)(value)}"] = n
                self._emit("stats")
            elif pid == CB_COMMAND_SUGGESTIONS:
                r = PacketReader(payload)
                rid, start, length = r.read_varint(), r.read_varint(), r.read_varint()
                found = []
                for _ in range(r.read_varint()):
                    text = r.read_str()
                    found.append((text, nbt_text_to_plain(r.read_nbt()) if r.read_bool() else None))
                self._emit("suggestions", id=rid, start=start, length=length, list=found)
            elif pid == CB_BLOCK_ENTITY_DATA:
                r = PacketReader(payload)
                self._emit("block_entity_data", pos=list(r.read_block_pos()), kind=r.read_varint(), tag=r.read_nbt())
            elif pid == CB_TAG_QUERY:
                r = PacketReader(payload)
                self._emit("tag_query", transaction=r.read_varint(), tag=r.read_nbt())
            elif pid == CB_BLOCK_CHANGED_ACK:
                seq = PacketReader(payload).read_varint()
                self._emit("block_changed_ack", sequence=seq)
            elif pid == CB_LEVEL_CHUNK_WITH_LIGHT:
                cx, cz = struct.unpack_from(">ii", payload, 0)
                self.chunks[(cx, cz)] = LazyChunk(payload, self.num_sections, self.min_y)
            elif pid == CB_SET_HELD_SLOT:
                self.held_slot = PacketReader(payload).read_varint()
                self._emit("held_slot", slot=self.held_slot)
            elif pid == CB_PLAYER_ABILITIES:
                self.abilities = payload[0]
            elif pid == CB_SET_HEALTH:
                r = PacketReader(payload)
                self.health = r.read_f32()
                self.food = r.read_varint()
                self.saturation = r.read_f32()
                self._emit(
                    "set_health",
                    health=round(self.health, 5),
                    food=self.food,
                    saturation=round(self.saturation, 5),
                )
            elif pid == CB_SET_EXPERIENCE:
                r = PacketReader(payload)
                self.xp_bar = r.read_f32()
                self.xp_level = r.read_varint()
                self.xp_total = r.read_varint()
                self._emit(
                    "set_experience",
                    bar=round(self.xp_bar, 5),
                    level=self.xp_level,
                    total=self.xp_total,
                )
            elif pid == CB_ADD_ENTITY:
                r = PacketReader(payload)
                eid = r.read_varint()
                euuid = r.read_uuid()
                etype = r.read_varint()
                ex = r.read_f64()
                ey = r.read_f64()
                ez = r.read_f64()
                epitch = r.read_i8() * (360.0 / 256.0)
                eyaw = r.read_i8() * (360.0 / 256.0)
                _head = r.read_i8()
                data = r.read_varint()
                vx = r.read_i16() / 8000.0
                vy = r.read_i16() / 8000.0
                vz = r.read_i16() / 8000.0
                ename = f"minecraft:{cat.entity_name(etype)}"
                self.entities[eid] = {
                    "id": eid,
                    "uuid": euuid,
                    "type": ename,
                    "x": ex,
                    "y": ey,
                    "z": ez,
                    "vx": vx,
                    "vy": vy,
                    "vz": vz,
                    "data": data,
                    "metadata": {},
                }
                self._emit(
                    "add_entity",
                    entity_id=eid,
                    entity_type=ename,
                    x=round(ex, 5),
                    y=round(ey, 5),
                    z=round(ez, 5),
                    vx=round(vx, 5),
                    vy=round(vy, 5),
                    vz=round(vz, 5),
                    data=data,
                )
            elif pid == CB_REMOVE_ENTITIES:
                r = PacketReader(payload)
                cnt = max(0, r.read_varint())
                ids = [r.read_varint() for _ in range(cnt)]
                for eid in ids:
                    self.entities.pop(eid, None)
                self._emit("remove_entities", entity_ids=ids)
            elif pid == CB_TELEPORT_ENTITY or pid == CB_ENTITY_POSITION_SYNC:
                r = PacketReader(payload)
                eid = r.read_varint()
                ex = r.read_f64()
                ey = r.read_f64()
                ez = r.read_f64()
                vx = r.read_f64()
                vy = r.read_f64()
                vz = r.read_f64()
                yaw = r.read_f32()
                pitch = r.read_f32()
                on_ground = r.read_bool()
                if eid in self.entities:
                    self.entities[eid].update({"x": ex, "y": ey, "z": ez, "vx": vx, "vy": vy, "vz": vz})
                self._emit(
                    "entity_pos",
                    entity_id=eid,
                    x=round(ex, 5),
                    y=round(ey, 5),
                    z=round(ez, 5),
                    vx=round(vx, 5),
                    vy=round(vy, 5),
                    vz=round(vz, 5),
                    on_ground=on_ground,
                )
            elif pid == CB_MOVE_ENTITY_POS or pid == CB_MOVE_ENTITY_POS_ROT:
                r = PacketReader(payload)
                eid = r.read_varint()
                dx = r.read_i16() / 4096.0
                dy = r.read_i16() / 4096.0
                dz = r.read_i16() / 4096.0
                if eid in self.entities:
                    self.entities[eid]["x"] += dx
                    self.entities[eid]["y"] += dy
                    self.entities[eid]["z"] += dz
                    e = self.entities[eid]
                    self._emit(
                        "entity_pos",
                        entity_id=eid,
                        x=round(e["x"], 5),
                        y=round(e["y"], 5),
                        z=round(e["z"], 5),
                    )
            elif pid == CB_SET_ENTITY_MOTION:
                r = PacketReader(payload)
                eid = r.read_varint()
                vx = r.read_i16() / 8000.0
                vy = r.read_i16() / 8000.0
                vz = r.read_i16() / 8000.0
                if eid in self.entities:
                    self.entities[eid].update({"vx": vx, "vy": vy, "vz": vz})
                self._emit(
                    "entity_motion",
                    entity_id=eid,
                    vx=round(vx, 5),
                    vy=round(vy, 5),
                    vz=round(vz, 5),
                )
            elif pid == CB_SET_ENTITY_DATA:
                r = PacketReader(payload)
                eid = r.read_varint()
                entries: dict[str, Any] = {}
                while r.remaining() > 0:
                    idx = r.read_u8()
                    if idx == 0xFF:
                        break
                    stype = r.read_varint()
                    if stype == 0:  # byte
                        entries[str(idx)] = r.read_i8()
                    elif stype == 1:  # varint
                        entries[str(idx)] = r.read_varint()
                    elif stype == 2:  # varlong
                        entries[str(idx)] = r.read_varlong()
                    elif stype == 3:  # float
                        entries[str(idx)] = round(r.read_f32(), 5)
                    elif stype == 4:  # string
                        entries[str(idx)] = r.read_str()
                    elif stype == 5:  # component
                        entries[str(idx)] = nbt_text_to_plain(r.read_nbt())
                    elif stype == 6:  # optional component
                        entries[str(idx)] = nbt_text_to_plain(r.read_nbt()) if r.read_bool() else None
                    elif stype == 7:  # slot
                        entries[str(idx)] = read_slot(r)
                    elif stype == 8:  # bool
                        entries[str(idx)] = r.read_bool()
                    elif stype == 9:  # rotations
                        entries[str(idx)] = [round(r.read_f32(), 4), round(r.read_f32(), 4), round(r.read_f32(), 4)]
                    elif stype == 10:  # block_pos
                        entries[str(idx)] = list(r.read_block_pos())
                    elif stype == 11:  # opt block_pos
                        entries[str(idx)] = list(r.read_block_pos()) if r.read_bool() else None
                    elif stype in (12, 14, 15, 19, 20):  # direction, block_state, opt_bs, opt_uint, pose
                        entries[str(idx)] = r.read_varint()
                    else:
                        if stype == 21:
                            self._emit("entity_pose", entity_id=eid, pose=r.read_varint())
                        elif stype in (31, 32):
                            self._emit("entity_state", entity_id=eid, state=r.read_varint())
                        break
                if eid in self.entities:
                    self.entities[eid]["metadata"].update(entries)
                self._emit("entity_data", entity_id=eid, entries=entries)
            elif pid == CB_SET_PASSENGERS:
                r = PacketReader(payload)
                vid = r.read_varint()
                cnt = max(0, r.read_varint())
                ps = [r.read_varint() for _ in range(cnt)]
                self._emit("set_passengers", vehicle_id=vid, passengers=ps)
            elif pid == CB_DAMAGE_EVENT:
                r = PacketReader(payload)
                eid = r.read_varint()
                dt = r.read_varint()
                cause = r.read_varint() - 1
                direct = r.read_varint() - 1
                self._emit(
                    "damage_event",
                    entity_id=eid,
                    damage_type=f"minecraft:{cat.damage_type_name(dt)}",
                    cause_entity=cause if cause >= 0 else None,
                    direct_entity=direct if direct >= 0 else None,
                )
            elif pid == CB_HURT_ANIMATION:
                r = PacketReader(payload)
                eid = r.read_varint()
                yaw = r.read_f32()
                self._emit("hurt_animation", entity_id=eid, yaw=round(yaw, 3))
            elif pid == CB_ENTITY_EVENT:
                r = PacketReader(payload)
                eid = r.read_i32()
                status = r.read_i8()
                self._emit("entity_event", entity_id=eid, status=status)
            elif pid == CB_LEVEL_EVENT:
                r = PacketReader(payload)
                ev_id = r.read_i32()
                bx, by, bz = r.read_block_pos()
                data = r.read_i32()
                self._emit("level_event", event_id=ev_id, pos=[bx, by, bz], data=data)
            elif pid == CB_EXPLODE:
                r = PacketReader(payload)
                ex = r.read_f64()
                ey = r.read_f64()
                ez = r.read_f64()
                self._emit("explode", x=round(ex, 4), y=round(ey, 4), z=round(ez, 4))
            elif pid == CB_OPEN_SCREEN:
                r = PacketReader(payload)
                self.open_window_id = r.read_varint()
                self.open_window_type = r.read_varint()
                self.open_window_title = nbt_text_to_plain(r.read_nbt())
                self.container_properties.clear()
                self._emit(
                    "open_screen",
                    window_id=self.open_window_id,
                    menu_type=self.open_window_type,
                    title=self.open_window_title,
                )
            elif pid == CB_CONTAINER_CLOSE:
                wid = PacketReader(payload).read_varint()
                if wid == self.open_window_id:
                    self.open_window_id = 0
                    self.open_window_type = None
                self._emit("container_close", window_id=wid)
            elif pid == CB_CONTAINER_SET_CONTENT:
                r = PacketReader(payload)
                wid = r.read_varint()
                self.state_ids[wid] = r.read_varint()
                cnt = max(0, r.read_varint())
                slots = [read_slot(r) for _ in range(cnt)]
                carried = read_slot(r) if r.remaining() > 0 else None
                self.cursor = carried
                if wid == 0:
                    self.player_inventory = slots
                else:
                    self.open_window_id = wid
                    self.open_window_slots = slots
                self._emit("container_set_content", window_id=wid, slot_count=len(slots))
            elif pid == CB_CONTAINER_SET_SLOT:
                r = PacketReader(payload)
                wid = r.read_varint()
                self.state_ids[wid] = r.read_varint()
                slot_idx = r.read_i16()
                item = read_slot(r)
                if wid == -1 and slot_idx == -1:
                    self.cursor = item
                elif wid == 0 and 0 <= slot_idx < len(self.player_inventory):
                    self.player_inventory[slot_idx] = item
                elif wid == self.open_window_id and 0 <= slot_idx < len(self.open_window_slots):
                    self.open_window_slots[slot_idx] = item
                self._emit("container_set_slot", window_id=wid, slot=slot_idx, item=item)
            elif pid == CB_SET_CURSOR_ITEM:
                self.cursor = read_slot(PacketReader(payload))
            elif pid == CB_CONTAINER_SET_DATA:
                r = PacketReader(payload)
                wid = r.read_varint()
                prop = r.read_i16()
                val = r.read_i16()
                self.container_properties[prop] = val
                self._emit("container_set_data", window_id=wid, property=prop, value=val)
            elif pid == CB_UPDATE_MOB_EFFECT:
                r = PacketReader(payload)
                eid = r.read_varint()
                eff_id = r.read_varint()
                amp = r.read_varint()
                dur = r.read_varint()
                flags = r.read_u8()
                ename = f"minecraft:{cat.effect_name(eff_id)}"
                if eid == self.entity_id:
                    self.active_effects[ename] = {"amplifier": amp, "duration": dur}
                self._emit(
                    "update_mob_effect",
                    entity_id=eid,
                    effect=ename,
                    amplifier=amp,
                    duration=dur,
                    flags=flags,
                )
            elif pid == CB_REMOVE_MOB_EFFECT:
                r = PacketReader(payload)
                eid = r.read_varint()
                eff_id = r.read_varint()
                ename = f"minecraft:{cat.effect_name(eff_id)}"
                if eid == self.entity_id:
                    self.active_effects.pop(ename, None)
                self._emit("remove_mob_effect", entity_id=eid, effect=ename)
            elif pid == CB_UPDATE_ATTRIBUTES:
                r = PacketReader(payload)
                eid = r.read_varint()
                cnt = max(0, r.read_varint())
                attrs: dict[str, Any] = {}
                for _ in range(cnt):
                    aid = r.read_varint()
                    base = r.read_f64()
                    mcnt = max(0, r.read_varint())
                    mods = []
                    for _ in range(mcnt):
                        mid = r.read_str()
                        amt = r.read_f64()
                        op = r.read_i8()
                        mods.append({"id": mid, "amount": round(amt, 6), "op": op})
                    aname = f"minecraft:{cat.attribute_name(aid)}"
                    attrs[aname] = {"base": round(base, 6), "modifiers": mods}
                if eid == self.entity_id:
                    self.attributes.update(attrs)
                self._emit("update_attributes", entity_id=eid, attributes=attrs)
            elif pid == CB_SOUND:
                r = PacketReader(payload)
                sid = r.read_varint()
                if sid == 0:
                    sname = r.read_str()
                    if r.read_bool():
                        _rng = r.read_f32()
                else:
                    sname = f"sound_{sid - 1}"
                category = r.read_varint()
                sx = r.read_i32() / 8.0
                sy = r.read_i32() / 8.0
                sz = r.read_i32() / 8.0
                vol = r.read_f32()
                pitch = r.read_f32()
                self._emit(
                    "sound",
                    sound=sname,
                    category=category,
                    x=round(sx, 2),
                    y=round(sy, 2),
                    z=round(sz, 2),
                    volume=round(vol, 3),
                    pitch=round(pitch, 3),
                )
            elif pid == CB_SOUND_ENTITY:
                r = PacketReader(payload)
                sid = r.read_varint()
                if sid == 0:
                    sname = r.read_str()
                    if r.read_bool():
                        r.read_f32()
                else:
                    sname = f"sound_{sid - 1}"
                self._emit("entity_sound", sound=sname, category=r.read_varint(), entity_id=r.read_varint(), volume=round(r.read_f32(), 3), pitch=round(r.read_f32(), 3))
            elif pid == CB_LEVEL_PARTICLES:
                r = PacketReader(payload)
                _long_dist = r.read_bool()
                _always = r.read_bool()
                px = r.read_f64()
                py = r.read_f64()
                pz = r.read_f64()
                _ox = r.read_f32()
                _oy = r.read_f32()
                _oz = r.read_f32()
                _spd = r.read_f32()
                cnt = r.read_i32()
                ptype = r.read_varint()
                self._emit(
                    "particles",
                    particle_id=ptype,
                    count=cnt,
                    x=round(px, 2),
                    y=round(py, 2),
                    z=round(pz, 2),
                )
            elif pid == CB_SYSTEM_CHAT:
                r = PacketReader(payload)
                message = r.read_nbt()
                text = nbt_text_to_plain(message)
                overlay = r.read_bool() if r.remaining() > 0 else False
                self.chat_log.append(text)
                self.chat_styles.append(styles(message))
                self._emit("system_chat", text=text, overlay=overlay)
            elif pid in (CB_DISGUISED_CHAT, CB_PLAYER_CHAT):
                r = PacketReader(payload)
                if pid == CB_PLAYER_CHAT:
                    r.read_varint(), r.read_uuid(), r.read_varint()
                    if r.read_bool():
                        r.read_bytes(256)
                    message = r.read_str()
                    r.read_i64(), r.read_i64()
                    for _ in range(r.read_varint()):
                        if r.read_varint() == 0:
                            r.read_bytes(256)
                    if r.read_bool():
                        message = r.read_nbt()
                    r.read_varint()
                else:
                    message = r.read_nbt()
                kind = r.read_varint() - 1
                name = r.read_nbt()
                target = r.read_nbt() if r.read_bool() else None
                kind_name = self.chat_types[kind].removeprefix("minecraft:") if 0 <= kind < len(self.chat_types) else str(kind)
                shown = [nbt_text_to_plain(x) for x in (name, target, message) if x is not None]
                self.chat_log.append(f"[{kind_name}] " + " | ".join(shown))
                self.chat_styles.append(styles([name, target or "", message]))
                self._emit("chat", chat_type=kind_name, signed=pid == CB_PLAYER_CHAT, text=shown)
            elif pid == CB_MAP_ITEM_DATA:
                r = PacketReader(payload)
                mid, scale, locked = r.read_varint(), r.read_u8(), r.read_bool()
                marks = None
                if r.read_bool():
                    marks = []
                    for _ in range(r.read_varint()):
                        mark = [r.read_varint(), r.read_u8(), r.read_u8(), r.read_u8()]
                        mark.append(nbt_text_to_plain(r.read_nbt()) if r.read_bool() else None)
                        marks.append(mark)
                patch = None
                width = r.read_u8()
                if width:
                    height, x, z = r.read_u8(), r.read_u8(), r.read_u8()
                    patch = [x, z, width, height, r.read_bytes(r.read_varint())]
                self._emit("map_data", id=mid, scale=scale, locked=locked, marks=marks, patch=patch)
            elif pid == CB_BOSS_EVENT:
                r = PacketReader(payload)
                buuid = r.read_uuid()
                action = r.read_varint()
                more: dict[str, Any] = {}
                if action in (0, 3):
                    more["name"] = nbt_text_to_plain(r.read_nbt())
                if action in (0, 2):
                    more["progress"] = round(r.read_f32(), 3)
                if action in (0, 4):
                    more["look"] = [r.read_varint(), r.read_varint()]
                if action in (0, 5):
                    more["flags"] = r.read_u8()
                self._emit("boss_event", action=action, **more)
        except Exception:
            # Keep connection alive even if a rare exotic sub-field fails to decode
            pass

    def _update_dim_bounds(self) -> None:
        if "nether" in self.dimension or "end" in self.dimension:
            self.min_y = 0
            self.num_sections = 16
        else:
            self.min_y = -64
            self.num_sections = 24

    # -------------------- Serverbound Actions --------------------

    def send_command(self, cmd: str) -> None:
        clean = cmd.lstrip("/")
        words = clean.split()
        if len(words) == 3 and words[0] == "gamerule":
            self.touched_rules.add(words[1])
        self._send_packet(SB_CHAT_COMMAND, pack_str(clean))

    def send_move(
        self,
        x: float,
        y: float,
        z: float,
        yaw: float | None = None,
        pitch: float | None = None,
        on_ground: bool = True,
    ) -> None:
        self.x, self.y, self.z = x, y, z
        flags = 0x01 if on_ground else 0x00
        if yaw is None and pitch is None:
            body = struct.pack(">dddb", x, y, z, flags)
            self._send_packet(SB_MOVE_PLAYER_POS, body)
        else:
            self.yaw = self.yaw if yaw is None else yaw
            self.pitch = self.pitch if pitch is None else pitch
            body = struct.pack(">dddffb", x, y, z, self.yaw, self.pitch, flags)
            self._send_packet(SB_MOVE_PLAYER_POS_ROT, body)

    def send_tick_end(self) -> None:
        self._send_packet(SB_CLIENT_TICK_END)

    def send_set_held_slot(self, slot: int) -> None:
        self._send_packet(SB_SET_CARRIED_ITEM, struct.pack(">h", slot % 9))

    def send_dig(self, x: int, y: int, z: int, status: int, face: int = 1) -> int:
        seq = self.next_seq()
        body = pack_varint(status) + pack_block_pos(x, y, z) + struct.pack(">b", face) + pack_varint(seq)
        self._send_packet(SB_PLAYER_ACTION, body)
        self.send_tick_end()
        return seq

    def send_place(
        self,
        x: int,
        y: int,
        z: int,
        face: int = 1,
        hand: int = 0,
        cursor_x: float = 0.5,
        cursor_y: float = 0.5,
        cursor_z: float = 0.5,
    ) -> int:
        seq = self.next_seq()
        body = (
            pack_varint(hand)
            + pack_block_pos(x, y, z)
            + pack_varint(face)
            + struct.pack(">fff", cursor_x, cursor_y, cursor_z)
            + b"\x00\x00"
            + pack_varint(seq)
        )
        self._send_packet(SB_USE_ITEM_ON, body)
        self.send_tick_end()
        return seq

    def send_use_item(self, hand: int = 0, yaw: float | None = None, pitch: float | None = None) -> int:
        seq = self.next_seq()
        yw = self.yaw if yaw is None else yaw
        pt = self.pitch if pitch is None else pitch
        body = pack_varint(hand) + pack_varint(seq) + struct.pack(">ff", yw, pt)
        self._send_packet(SB_USE_ITEM, body)
        self.send_tick_end()
        return seq

    def send_interact(self, target_eid: int, action: int = 0, hand: int = 0, sneaking: bool = False,
                      at: tuple[float, float, float] = (0.0, 0.0, 0.0)) -> None:
        # action: 0 = interact, 1 = attack, 2 = interact_at
        body = pack_varint(target_eid) + pack_varint(action)
        if action == 2:
            body += struct.pack(">fff", *at)
        if action != 1:
            body += pack_varint(hand)
        body += b"\x01" if sneaking else b"\x00"
        self._send_packet(SB_INTERACT, body)
        self.send_tick_end()

    send_interact_entity = send_interact

    def send_container_click(
        self, window_id: int, slot: int, button: int = 0, mode: int = 0
    ) -> None:
        body = (
            pack_varint(window_id)
            + pack_varint(self.state_ids.get(window_id, 0))
            + struct.pack(">hb", slot, button)
            + pack_varint(mode)
            + pack_varint(0)  # changed slots map (0)
            + b"\x00"  # hashed carried item (empty optional)
        )
        self._send_packet(SB_CONTAINER_CLICK, body)
        self.send_tick_end()

    def send_container_close(self, window_id: int) -> None:
        self._send_packet(SB_CONTAINER_CLOSE, pack_varint(window_id))

    send_close_container = send_container_close

    def send_container_button_click(self, window_id: int, button_id: int) -> None:
        self._send_packet(SB_CONTAINER_BUTTON_CLICK, pack_varint(window_id) + pack_varint(button_id))

    def send_select_bundle_item(self, slot: int, index: int) -> None:
        self._send_packet(SB_BUNDLE_ITEM_SELECTED, pack_varint(slot) + pack_varint(index))

    def send_edit_book(self, slot: int, pages: list[str], title: str | None = None) -> None:
        body = pack_varint(slot) + pack_varint(len(pages)) + b"".join(map(pack_str, pages))
        self._send_packet(SB_EDIT_BOOK, body + (b"\0" if title is None else b"\1" + pack_str(title)))

    def send_rename_item(self, name: str) -> None:
        self._send_packet(SB_RENAME_ITEM, pack_str(name))

    def send_select_trade(self, slot: int) -> None:
        self._send_packet(SB_SELECT_TRADE, pack_varint(slot))

    def send_player_command(self, action: int, jump_boost: int = 0) -> None:
        body = pack_varint(self.entity_id) + pack_varint(action) + pack_varint(jump_boost)
        self._send_packet(SB_PLAYER_COMMAND, body)

    def send_abilities(self, flying: bool) -> None:
        self._send_packet(SB_PLAYER_ABILITIES, b"\x02" if flying else b"\x00")

    def send_player_input(self, flags: int) -> None:
        self._send_packet(SB_PLAYER_INPUT, struct.pack(">B", flags))

    def send_client_command(self, action: int = 0) -> None:
        self._send_packet(SB_CLIENT_COMMAND, pack_varint(action))

    def send_chat(self, message: str) -> None:
        body = pack_str(message) + struct.pack(">qq", int(time.time() * 1000), 0) + b"\x00" + pack_varint(0) + b"\x00" * 3 + b"\x00"
        self._send_packet(SB_CHAT, body)

    def send_pick_block(self, x: int, y: int, z: int, data: bool = False) -> None:
        self._send_packet(SB_PICK_FROM_BLOCK, pack_block_pos(x, y, z) + (b"\x01" if data else b"\x00"))

    def send_pick_entity(self, eid: int, data: bool = False) -> None:
        self._send_packet(SB_PICK_FROM_ENTITY, pack_varint(eid) + (b"\x01" if data else b"\x00"))

    def send_move_vehicle(
        self, x: float, y: float, z: float, yaw: float = 0.0, pitch: float = 0.0, on_ground: bool = True
    ) -> None:
        body = struct.pack(">dddffB", x, y, z, yaw, pitch, 1 if on_ground else 0)
        self._send_packet(SB_MOVE_VEHICLE, body)

    def get_block_from_chunks(self, x: int, y: int, z: int) -> str | None:
        if (x, y, z) in self.blocks_seen:
            return self.blocks_seen[(x, y, z)]
        cx, cz = x // 16, z // 16
        ch = self.chunks.get((cx, cz))
        if ch is None:
            return None
        si = (y - ch["min_y"]) // 16
        if si < 0 or si >= len(ch["sections_blocks"]):
            return None
        lx, ly, lz = x % 16, (y - ch["min_y"]) % 16, z % 16
        idx = ly * 256 + lz * 16 + lx
        st_id = ch["sections_blocks"][si][idx]
        return get_catalog().state_name(st_id)
