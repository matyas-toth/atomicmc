"""What a client is told, reduced to its meaning: raw clientbound packets of a stretch of time become a
comparable dict. Shared by both targets, nothing in here knows which server sent the packets.

Entity ids are replaced by names in order of appearance, state updates (entity data, attributes,
equipment, positions) by the state they lead to, everything else is listed in order."""

from __future__ import annotations

import json
from typing import Any

from .components import ADVANCEMENT, RECIPE_ENTRY, read_stack, skip
from .mc_protocol import PacketReader, ProtocolClient

NAMES = """bundle_delimiter add_entity animate award_stats block_changed_ack block_destruction block_entity_data block_event
block_update boss_event change_difficulty chunk_batch_finished chunk_batch_start chunks_biomes clear_titles
command_suggestions commands container_close container_set_content container_set_data container_set_slot cookie_request
cooldown custom_chat_completions custom_payload damage_event debug_sample delete_chat disconnect disguised_chat
entity_event entity_position_sync explode forget_level_chunk game_event horse_screen_open hurt_animation
initialize_border keep_alive level_chunk_with_light level_event level_particles light_update login map_item_data
merchant_offers move_entity_pos move_entity_pos_rot move_minecart_along_track move_entity_rot move_vehicle open_book
open_screen open_sign_editor ping pong_response place_ghost_recipe player_abilities player_chat player_combat_end
player_combat_enter player_combat_kill player_info_remove player_info_update player_look_at player_position
player_rotation recipe_book_add recipe_book_remove recipe_book_settings remove_entities remove_mob_effect reset_score
resource_pack_pop resource_pack_push respawn rotate_head section_blocks_update select_advancements_tab server_data
set_action_bar_text set_border_center set_border_lerp_size set_border_size set_border_warning_delay
set_border_warning_distance set_camera set_chunk_cache_center set_chunk_cache_radius set_cursor_item
set_default_spawn_position set_display_objective set_entity_data set_entity_link set_entity_motion set_equipment
set_experience set_health set_held_slot set_objective set_passengers set_player_inventory set_player_team set_score
set_simulation_distance set_subtitle_text set_time set_title_text set_titles_animation sound_entity sound
start_configuration stop_sound store_cookie system_chat tab_list tag_query take_item_entity teleport_entity
test_instance_block_status ticking_state ticking_step transfer update_advancements update_attributes update_mob_effect
update_recipes update_tags projectile_power custom_report_details server_links waypoint clear_dialog show_dialog""".split()

# Follow from wall-clock time, from chunks (compared elsewhere) or from the harness itself.
SKIP = {
    "keep_alive", "level_chunk_with_light", "light_update", "chunk_batch_start", "chunk_batch_finished", "bundle_delimiter", "set_time",
    "forget_level_chunk", "ticking_state", "ticking_step", "commands", "server_data", "update_advancements", "recipe_book_add",
}
HARNESS_LINES = ("commands.tick.", "commands.time.query")
# Packets that begin with an entity id.
ENTITY_FIRST = {
    "animate", "hurt_animation", "block_destruction", "remove_mob_effect", "update_mob_effect", "set_camera",
    "projectile_power", "player_combat_kill",
}


def text_of(tag: Any) -> Any:
    """A component without encoding choices: plain text as string, numbers as text."""
    if isinstance(tag, dict):
        if set(tag) == {""}:
            return text_of(tag[""])
        out = {k: text_of(v) for k, v in sorted(tag.items())}
        if set(out) == {"text"}:
            return out["text"]
        return out
    if isinstance(tag, (list, tuple)):
        return [text_of(t) for t in tag]
    if isinstance(tag, bool):
        return str(int(tag))
    if isinstance(tag, (int, float)):
        return str(tag)
    return tag


def _nbt(r: PacketReader) -> Any:
    return text_of(r.read_nbt())


class View:
    """Collects packets of one client; `take()` returns what they mean since the last call."""

    def __init__(self, bot: ProtocolClient, names: dict[int, str]) -> None:
        self.names = names
        self.count: dict[str, int] = {}
        self.pos: dict[str, list[float]] = {}
        self.center: tuple[int, int, int] | None = None
        self.raw: list[tuple[str, bytes]] = []
        self.known: dict[tuple[str, str, Any], Any] = {}
        self.known: dict[tuple[str, str, Any], Any] = {}
        bot.packet_tap = self

    def add(self, pid: int, payload: bytes) -> None:
        name = NAMES[pid] if pid < len(NAMES) else hex(pid)
        if name not in SKIP or self.books and name in ("recipe_book_add", "update_advancements"):
            self.raw.append((name, bytes(payload)))

    def _entity(self, eid: int, kind: str = "?") -> str:
        if eid not in self.names:
            self.count[kind] = self.count.get(kind, 0) + 1
            self.names[eid] = f"{kind}#{self.count[kind]}"
        return self.names[eid]

    first_window: int | None = None
    # Whether recipes and advancements are of interest
    books = False

    @staticmethod
    def _part(r: PacketReader, grammar: Any) -> str:
        start = r.pos
        skip(r, grammar)
        return bytes(r.buf[start : r.pos]).hex()

    def _book(self, ev: list[Any], name: str, r: PacketReader) -> None:
        if name == "recipe_book_add":
            entries = {}
            for _ in range(r.read_varint()):
                i = r.read_varint()
                entries[str(i)] = self._part(r, RECIPE_ENTRY) + f"/{r.read_u8()}"
            ev.append([name, entries, r.read_bool()])
        elif name == "recipe_book_remove":
            ev.append([name, sorted(r.read_varint() for _ in range(r.read_varint()))])
        elif name == "place_ghost_recipe":
            ev.append([name, self._window(r.read_varint()), self._part(r, "R")])
        elif name == "update_advancements":
            reset, added, progress = r.read_bool(), {}, {}
            for _ in range(r.read_varint()):
                i = r.read_str()
                added[i] = [self._part(r, g) for g in ADVANCEMENT]
            removed = sorted(r.read_str() for _ in range(r.read_varint()))
            for _ in range(r.read_varint()):
                i = r.read_str()
                got = progress[i] = {}
                for _ in range(r.read_varint()):
                    c = r.read_str()
                    got[c] = r.read_bool()
                    if got[c]:
                        r.read_i64()
            ev.append([name, reset, added, removed, progress, r.read_bool()])

    def assume(self, who: str, at: tuple[float, float, float]) -> None:
        """What a client that has been around for a while knows about a player at rest."""
        self.pos[who] = list(at)
        for k, v in (("pos", [round(x, 2) for x in at]), ("rot", [0, 0]), ("head", 0)):
            self.known[("state", who, k)] = v
        self.known[("attributes", who, MAX_HEALTH)] = [20.0, []]
        self.known[("own", "set_experience", "")] = "00" * 6
        for i in range(46):
            self.known[("slots", "0", i)] = "00"

    def take(self, only: set[str] | None = None) -> dict[str, Any]:
        """`only` limits the result to these entities (by name) and to packets about none."""
        out: dict[str, Any] = {"events": []}
        raw, self.raw = self.raw, []
        for name, b in raw:
            try:
                self._one(out, name, PacketReader(b), b, only)
            except Exception as e:  # noqa: BLE001 - a packet that cannot be read is a finding
                out["events"].append(f"{name} unreadable ({e}) {b[:40].hex()}")
        return {k: v for k, v in out.items() if v}

    def _window(self, win: int, opens: bool = False) -> int:
        """Screens are numbered over the whole life of a player; count from the first one seen."""
        if opens and self.first_window is None:
            self.first_window = win
        return win if win <= 0 or self.first_window is None else (win - self.first_window) % 100 + 1

    def _one(self, out: dict[str, Any], name: str, r: PacketReader, b: bytes, only: set[str] | None) -> None:
        ev = out["events"]

        def about(who: str) -> bool:
            return only is None or who in only

        def put(group: str, who: str, key: Any, value: Any) -> None:
            # Repeating what the client already knows says nothing (positions are refreshed by the clock).
            if (about(who) or group in ("own", "slots")) and self.known.get((group, who, key)) != value:
                self.known[(group, who, key)] = value
                out.setdefault(group, {}).setdefault(who, {})[str(key)] = value

        def rest() -> str:
            return b[r.pos :].hex()

        if self.books and name in ("recipe_book_add", "recipe_book_remove", "place_ghost_recipe", "update_advancements"):
            return self._book(ev, name, r)
        if name == "system_chat":
            t = _nbt(r)
            if not any(k in json.dumps(t) for k in HARNESS_LINES):
                ev.append(["chat", t, r.read_bool()])
        elif name == "add_entity":
            eid, _, kind = r.read_varint(), r.read_uuid(), r.read_varint()
            who = self._entity(eid, f"type{kind}")
            p = self.pos[who] = [r.read_f64() for _ in range(3)]
            pitch, yaw, head, extra = r.read_u8(), r.read_u8(), r.read_u8(), r.read_varint()
            for k, v in (("pos", [round(v, 2) for v in p]), ("rot", [yaw, pitch]), ("head", head)):
                self.known[("state", who, k)] = v
            if about(who):
                ev.append(["add", who, *[round(v, 3) for v in p], pitch, yaw, head, extra])
        elif name == "remove_entities":
            gone = [self._entity(r.read_varint()) for _ in range(r.read_varint())]
            for k in [k for k in self.known if k[1] in gone]:
                del self.known[k]
            gone = [g for g in gone if about(g)]
            if gone:
                ev.append(["remove", sorted(gone)])
        elif name == "set_entity_data":
            who = self._entity(r.read_varint())
            for i, v in _data(r):
                put("data", who, i, v)
        elif name == "update_attributes":
            who = self._entity(r.read_varint())
            for _ in range(r.read_varint()):
                attr, base = r.read_varint(), r.read_f64()
                mods = sorted([r.read_str(), round(r.read_f64(), 6), r.read_varint()] for _ in range(r.read_varint()))
                if attr == MAX_HEALTH:
                    # Paper folds the modifiers of a player's own maximum into the base every other time.
                    base, mods = base + sum(m[1] for m in mods if m[2] == 0), []
                    if base == 20.0 and ("attributes", who, attr) not in self.known:
                        continue  # what a client assumes anyway
                put("attributes", who, attr, [round(base, 6), mods])
        elif name == "set_equipment":
            who = self._entity(r.read_varint())
            more = 0x80
            while more:
                s = r.read_u8()
                more = s & 0x80
                put("equipment", who, s & 0x7F, read_stack(r))
        elif name.startswith("move_entity"):
            who = self._entity(r.read_varint())
            if name != "move_entity_rot":
                p = self.pos.setdefault(who, [0.0] * 3)
                for i in range(3):
                    p[i] += r.read_i16() / 4096.0
                put("state", who, "pos", [round(v, 2) for v in p])
            if name != "move_entity_pos":
                put("state", who, "rot", [r.read_u8(), r.read_u8()])
        elif name in ("entity_position_sync", "teleport_entity"):
            who = self._entity(r.read_varint())
            self.pos[who] = [r.read_f64() for _ in range(3)]
            for _ in range(3):
                r.read_f64()
            put("state", who, "pos", [round(v, 2) for v in self.pos[who]])
            put("state", who, "rot", [int(r.read_f32() * 256 / 360 // 1) & 255 for _ in range(2)])
        elif name == "rotate_head":
            put("state", self._entity(r.read_varint()), "head", r.read_u8())
        elif name == "set_entity_motion":
            put("motion", self._entity(r.read_varint()), "last", [r.read_i16() for _ in range(3)])
        elif name == "set_passengers":
            who = self._entity(r.read_varint())
            ev.append(["passengers", who, [self._entity(r.read_varint()) for _ in range(r.read_varint())]])
        elif name == "take_item_entity":
            ev.append(["take", self._entity(r.read_varint()), self._entity(r.read_varint()), r.read_varint()])
        elif name == "entity_event":
            who = self._entity(r.read_i32())
            if about(who):
                ev.append(["entity_event", who, r.read_u8()])
        elif name == "sound":
            holder, src = r.read_varint(), r.read_varint()
            at = [r.read_i32() / 8 for _ in range(3)]
            ev.append(["sound", holder, src, at, round(r.read_f32(), 3)])
        elif name == "sound_entity":
            holder, src, who = r.read_varint(), r.read_varint(), self._entity(r.read_varint())
            if about(who):
                ev.append(["sound_entity", holder, src, who, round(r.read_f32(), 3)])
        elif name == "player_info_update":
            acts = r.read_u8()
            if acts == 0x10:
                return  # latency
            for _ in range(r.read_varint()):
                r.read_uuid()
            ev.append(["player_info", acts, len(b)] if acts != 0xFF else ["player_info", acts])
        elif name == "waypoint":
            op, _, who = r.read_varint(), r.read_bool(), r.read_uuid()
            put("own", "waypoints", who, "gone" if op == 1 else rest())
        elif name == "container_set_content":
            win, _ = r.read_varint(), r.read_varint()
            for i in range(r.read_varint()):
                put("slots", str(self._window(win)), i, read_stack(r))
        elif name == "container_set_slot":
            win, _, i = r.read_varint(), r.read_varint(), r.read_i16()
            put("slots", str(self._window(win)), i, read_stack(r))
        elif name in ("player_abilities", "set_health", "set_experience", "set_held_slot", "set_cursor_item", "set_chunk_cache_radius", "set_simulation_distance"):
            put("own", name, "", b.hex())
        elif name == "player_position":
            r.read_varint()
            ev.append([name, rest()])
        elif name == "player_combat_kill":
            ev.append([name, self._entity(r.read_varint()), _nbt(r)])
        elif name == "boss_event":
            r.read_uuid()
            op = r.read_varint()
            title = _nbt(r) if op in (0, 3) else {}
            title.get("hover_event", {}).pop("uuid", None)
            ev.append([name, op, title, rest()])
        elif name == "open_screen":
            ev.append([name, self._window(r.read_varint(), True), r.read_varint(), _nbt(r)])
        elif name in ("merchant_offers", "container_set_data", "container_close"):
            ev.append([name, self._window(r.read_varint()), rest()])
        elif name == "horse_screen_open":
            ev.append([name, self._window(r.read_varint(), True), r.read_varint(), self._entity(r.read_i32())])
        elif name == "set_entity_link":
            who, to = r.read_i32(), r.read_i32()
            ev.append([name, self._entity(who), self._entity(to) if to else 0])
        elif name in ("respawn", "login"):
            ev.append([name])
        elif name == "damage_event":
            who, kind, by = self._entity(r.read_varint()), r.read_varint(), [r.read_varint() - 1, r.read_varint() - 1]
            if about(who):
                ev.append([name, who, kind, *[self._entity(x) if x >= 0 else 0 for x in by], rest()])
        elif name in ENTITY_FIRST:
            who = self._entity(r.read_varint())
            if about(who):
                ev.append([name, who, rest()])
        elif name == "section_blocks_update":
            v = r.read_u64()
            sx, sy, sz = _signed(v >> 42, 22), _signed(v, 20), _signed(v >> 20, 22)
            for _ in range(r.read_varint()):
                c = r.read_varlong()
                self._block(out, (sx * 16 + (c >> 8 & 15), sy * 16 + (c & 15), sz * 16 + (c >> 4 & 15)), c >> 12)
        elif name == "block_update":
            self._block(out, r.read_block_pos(), r.read_varint())
        else:
            ev.append([name, b.hex()])


    def _block(self, out: dict[str, Any], pos: tuple[int, int, int], state: int) -> None:
        """Block changes in the arena by position; what goes on in the terrain far below is not ours."""
        if self.center is not None and max(abs(a - b) for a, b in zip(pos, self.center)) <= 14:
            out.setdefault("blocks", {})[",".join(map(str, pos))] = state


def _signed(v: int, bits: int) -> int:
    v &= (1 << bits) - 1
    return v - (1 << bits) if v >> (bits - 1) else v


def _data(r: PacketReader) -> list[tuple[int, str]]:
    """Entity data entries as (index, serializer and raw value)."""
    out = []
    while True:
        if r.pos >= len(r.buf):
            return out  # an item with components took the rest
        i = r.read_u8()
        if i == 0xFF:
            return out
        kind = r.read_varint()
        start = r.pos
        if kind in (0, 8):
            r.read_u8()
        elif kind in (1, 12, 14, 15, 20, 21) or kind >= 22 and kind not in (29, 33, 34):
            r.read_varint()
        elif kind == 2:
            r.read_varlong()
        elif kind == 3:
            r.read_f32()
        elif kind == 4:
            r.read_str()
        elif kind == 5:
            r.read_nbt()
        elif kind == 6:
            if r.read_bool():
                r.read_nbt()
        elif kind == 7:
            out.append((i, "7:" + read_stack(r)))
            continue
        elif kind in (9, 33):
            r.read_bytes(12)
        elif kind == 10:
            r.read_i64()
        elif kind == 11:
            if r.read_bool():
                r.read_i64()
        elif kind == 13:
            if r.read_bool():
                r.read_bytes(16)
        elif kind == 16:
            r.read_nbt()
        elif kind == 17:
            if r.read_varint() == ENTITY_EFFECT:
                r.read_i32()
        elif kind == 18:
            seen = []
            for _ in range(r.read_varint()):
                p = r.read_varint()
                seen.append((p, r.read_i32() if p == ENTITY_EFFECT else 0))
            # The order is that of a hash map over objects without a stable hash.
            out.append((i, f"18:{sorted(seen)}"))
            continue
        elif kind == 19:
            for _ in range(3):
                r.read_varint()
        elif kind == 34:
            r.read_bytes(16)
        else:
            raise ValueError(f"serializer {kind}")
        out.append((i, f"{kind}:{r.buf[start:r.pos].hex()}"))


MAX_HEALTH = 19
ENTITY_EFFECT = 20  # particle type with a colour


def tap(bot: ProtocolClient, names: dict[int, str]) -> View:
    return View(bot, names)


def report(a: Any, b: Any, path: str = "") -> list[str]:
    """Readable differences between two views."""
    if a == b:
        return []
    if isinstance(a, dict) and isinstance(b, dict):
        out = []
        for k in sorted(set(a) | set(b)):
            out += report(a.get(k), b.get(k), f"{path}.{k}")
        return out
    if isinstance(a, list) and isinstance(b, list) and path.endswith("events"):
        ka, kb = [json.dumps(x) for x in a], [json.dumps(x) for x in b]
        out = []
        for x in ka:
            if x in kb:
                kb.remove(x)
            else:
                out.append(f"{path} - {x}")
        return out + [f"{path} + {x}" for x in kb] or [f"{path}: order differs"]
    return [f"{path}: {json.dumps(a)} != {json.dumps(b)}"]

