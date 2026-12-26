"""Items that do what their components say, whatever item they are."""

from __future__ import annotations

import re
import struct
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from harness.mc_protocol import pack_varint
from harness.registries import get_catalog
from scenarios.beasts import FOE, ME, sounds, yard
from scenarios.villagers import Yard

SB_SET_CREATIVE_MODE_SLOT = 0x37
FOE1 = "@e[tag=foe,limit=1]"
OFFHAND, MAINHAND = 1, 0


def _tidy(s: str) -> str:
    """NBT with what is in a compound sorted by name: its order there is an accident."""
    at = 0

    def value() -> str:
        nonlocal at
        if s[at] in "{[":
            end, parts = "}" if s[at] == "{" else "]", []
            at += 1
            while s[at] != end:
                start = at
                while s[at] not in ",{[" + end:
                    at += _quoted(s, at)
                part = s[start:at]
                while s[at] not in "," + end:
                    part += value() if s[at] in "{[" else s[at : at + _quoted(s, at)]
                    if s[at] not in "," + end and s[at] not in "{[":
                        at += _quoted(s, at)
                parts.append(part.strip())
                if s[at] == ",":
                    at += 1
            at += 1
            return "{" + ", ".join(sorted(parts)) + "}" if end == "}" else "[" + ", ".join(parts) + "]"
        return s[at]

    out = ""
    while at < len(s):
        if s[at] in "{[":
            out += value()
        else:
            n = _quoted(s, at)
            out += s[at : at + n]
            at += n
    return out


def _quoted(s: str, at: int) -> int:
    """How many characters to the end of what is quoted here; 1 when nothing is."""
    if s[at] not in "\"'":
        return 1
    end = at + 1
    while end < len(s) and s[end] != s[at]:
        end += 2 if s[end] == "\\" else 1
    return min(end + 1, len(s)) - at


def _tail(s: str) -> str:
    return _tidy(re.sub(r"^commands\.data\.entity\.query\([^,]*, |\)$", "", s))


def _start(ctx: ScenarioContext, mode: str = "survival") -> Yard:
    y = yard(ctx, "stone")
    ctx.ask("gamerule naturalRegeneration false")
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)} 0 0")
    ctx.ask(f"gamemode {mode} {ME}")
    ctx.bot.send_set_held_slot(0)
    ctx.bot.drain(0.05)
    ctx.bot.events.clear()
    return y


def _hold(y: Yard, item: str, count: int = 1, slot: str = "weapon.mainhand") -> None:
    y.ask(f"item replace entity {ME} {slot} with {item} {count}")
    y.ctx.step_ticks(1)


def _held(y: Yard, path: str = "") -> str:
    return _tail(y.get("SelectedItem" + path, ME))


def _mine(y: Yard, path: str) -> str:
    return _tail(y.get(path, ME))


def _health(y: Yard) -> float:
    return float(re.findall(r"([\d.]+)f", y.get("Health", FOE1))[-1])


def _effects(y: Yard, who: str = ME) -> list[str]:
    s = y.get("active_effects", who)
    return sorted(re.findall(r'id: "minecraft:(\w+)"', s))


def _stacks(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    for item, n in (("stone[max_stack_size=5]", 12), ("diamond[max_stack_size=16]", 20), ("ender_pearl[max_stack_size=99]", 120)):
        ctx.ask(f"clear {ME}")
        ctx.ask(f"give {ME} {item} {n}")
        y.check(item.split("[")[0], re.findall(r"count: (\d+)", _mine(y, "Inventory")))
    ctx.ask(f"clear {ME}")
    for _ in range(3):
        y.ask(f"summon item {y.rel(0.5, 0, 0.5)} {{Item:{{id:stick,count:2,components:{{max_stack_size:3}}}}}}")
    ctx.step_ticks(30)
    y.check("picked_up", re.findall(r"count: (\d+)", _mine(y, "Inventory")))


def _dig(y: Yard, x: int, z: int) -> None:
    p = y.ctx.abs_pos(x, 0, z)
    y.ctx.bot.send_dig(*p, 0)
    y.ctx.step_ticks(1)
    y.ctx.bot.send_dig(*p, 2)
    y.ctx.step_ticks(2)


def _digs(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    tool = 'tool={default_mining_speed:1000f,damage_per_block:2,rules:[{blocks:"stone",correct_for_drops:true},{blocks:"glass",speed:0.01f}]}'
    _hold(y, f"stick[{tool},max_damage=5,damage=0,max_stack_size=1]")
    for x, b in ((2, "stone"), (-2, "iron_block"), (0, "glass")):
        y.put(x, 0, 2, b)
    ctx.step_ticks(1)
    _dig(y, 2, 2)
    y.check("stone", [ctx.get_block(2, 0, 2), y.count("item"), _held(y)])
    _dig(y, 0, 2)
    y.check("glass", [ctx.get_block(0, 0, 2), _held(y)])
    _dig(y, -2, 2)
    y.check("iron", [ctx.get_block(-2, 0, 2), y.count("item"), _held(y)])
    y.put(2, 0, 2, "stone")
    _dig(y, 2, 2)
    y.check("breaks", [ctx.get_block(2, 0, 2), _held(y)])


def _hits(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    y.ask(f"summon cow {y.rel(0.5, 0, 2.5)} {{NoAI:1b,Tags:[foe],{FOE}}}")
    mods = 'attribute_modifiers=[{type:attack_damage,id:base_attack_damage,amount:9d,operation:add_value,slot:mainhand}]'
    _hold(y, f"stick[weapon={{item_damage_per_attack:3}},max_damage=10,damage=0,max_stack_size=1,{mods}]")
    ctx.step_ticks(20)
    eid = _eid(ctx, "cow")
    ctx.bot.send_interact(eid, action=1)
    ctx.step_ticks(2)
    y.check("hurts", 900 - _health(y))
    y.check("wears", _held(y))
    y.check("damage", y.ask(f"attribute {ME} attack_damage get")[-1:])


def _eid(ctx: ScenarioContext, kind: str) -> int:
    ctx.bot.drain(0.05)
    for e in reversed(ctx.bot.events):
        if e["type"] == "add_entity" and e.get("entity_type") == f"minecraft:{kind}":
            return e["entity_id"]
    return -1


def _use(ctx: ScenarioContext, ticks: int, hand: int = MAINHAND) -> None:
    ctx.bot.send_use_item(hand, 0.0, 0.0)
    ctx.step_ticks(ticks)


def _eats(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    effects = [
        "{type:apply_effects,effects:[{id:speed,duration:20000,amplifier:1},{id:glowing,duration:10000}]}",
        "{type:remove_effects,effects:[haste]}",
        "{type:play_sound,sound:\"entity.cow.milk\"}",
    ]
    y.ask(f"effect give {ME} haste 100 0")
    y.ask(f"effect give {ME} luck 100 0")
    _hold(y, f"stick[food={{nutrition:5,saturation:2.0f,can_always_eat:true}},consumable={{consume_seconds:0.5f,animation:drink,sound:\"entity.generic.drink\",on_consume_effects:[{','.join(effects)}]}},use_remainder={{id:bowl}}]", 2)
    ctx.bot.events.clear()
    _use(ctx, 15)
    ctx.bot.drain(0.1)
    y.check("one_left", _held(y))
    y.check("rest", re.findall(r'id: "minecraft:(\w+)"', _mine(y, "Inventory")))
    y.check("effects", _effects(y))
    y.check("sounds", sounds(ctx, "cow.milk", "generic.drink", "burp"))


def _hungry(ctx: ScenarioContext) -> None:
    """Without a consumable it is no food, and neither is what cannot be eaten when full."""
    y = _start(ctx)
    y.ask(f"effect give {ME} saturation 1 20")
    ctx.step_ticks(3)
    for name, item in (
        ("bare", "stick[food={nutrition:5,saturation:2.0f,can_always_eat:true}]"),
        ("full", "stick[food={nutrition:5,saturation:2.0f},consumable={consume_seconds:0.2f}]"),
        ("gone", "golden_apple[!consumable]"),
        ("no_food", "bread[!food]"),
    ):
        _hold(y, item, 3)
        _use(ctx, 45)
        y.check(name, _held(y, ".count"))
        ctx.step_ticks(2)
    y.ask(f"effect give {ME} hunger 10 255 true")
    y.until(lambda: int(_mine(y, "foodLevel")) < 10, 400, 5)
    y.ask(f"effect clear {ME}")
    ctx.step_ticks(2)
    before = int(_mine(y, "foodLevel"))
    _hold(y, "stick[food={nutrition:5,saturation:2.0f},consumable={consume_seconds:0.2f}]", 3)
    _use(ctx, 10)
    y.check("feeds", [before < 10, int(_mine(y, "foodLevel")) - before, _held(y, ".count")])


def _drinks(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    for name, item in (
        ("potion", "potion[potion_contents={potion:swiftness,custom_effects:[{id:glowing,duration:400,amplifier:2},{id:infested,duration:-1}],custom_color:255}]"),
        ("short", "potion[potion_contents={potion:long_swiftness},potion_duration_scale=0.1f]"),
        ("ominous", "ominous_bottle[ominous_bottle_amplifier=3]"),
        ("stew", "suspicious_stew[suspicious_stew_effects=[{id:luck,duration:50},{id:unluck}]]"),
    ):
        y.ask(f"effect clear {ME}")
        _hold(y, item)
        y.check(name + "_item", _held(y))
        _use(ctx, 34)
        s = _mine(y, "active_effects")
        l = re.findall(r"\{[^}]*\}", s)
        n = lambda t: re.search(r"duration: (-?\d+)", t)
        y.check(name, sorted([re.search(r":(\w+)\"", t).group(1), re.sub(r"duration: \d+, ", "", t), int(n(t).group(1)) // 200 if n(t) else None] for t in l))


def _cools(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    _hold(y, "snowball[use_cooldown={seconds:30f,cooldown_group:\"a:b\"}]", 5)
    _use(ctx, 2)
    y.check("thrown", _held(y, ".count"))
    _use(ctx, 2)
    y.check("waits", _held(y, ".count"))
    _hold(y, "egg[use_cooldown={seconds:1f,cooldown_group:\"a:b\"}]", 5)
    _use(ctx, 2)
    y.check("same_group", _held(y, ".count"))
    _hold(y, "egg", 5)
    _use(ctx, 2)
    y.check("others", _held(y, ".count"))
    ctx.step_ticks(620)
    _hold(y, "snowball[use_cooldown={seconds:30f,cooldown_group:\"a:b\"}]", 5)
    _use(ctx, 2)
    y.check("again", _held(y, ".count"))


def _wears(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    _hold(y, "stick[equippable={slot:head,equip_sound:\"item.armor.equip_iron\"},attribute_modifiers=[{type:armor,id:\"a:b\",amount:4d,operation:add_value,slot:head}]]", 3)
    ctx.bot.events.clear()
    _use(ctx, 3)
    ctx.bot.drain(0.1)
    y.check("held", _held(y))
    y.check("head", _mine(y, "equipment.head"))
    y.check("armor", y.ask(f"attribute {ME} armor get")[-1:])
    y.check("sounds", sounds(ctx, "equip"))
    _hold(y, "iron_helmet")
    _use(ctx, 3)
    y.check("swapped", [_held(y, ".id"), _mine(y, "equipment.head.id")])
    _hold(y, "iron_helmet[equippable={slot:head,swappable:false}]")
    _use(ctx, 3)
    y.check("stays", _mine(y, "equipment.head.components"))
    _hold(y, "iron_boots[!equippable]")
    _use(ctx, 3)
    y.check("no_boots", _held(y, ".id"))


def _glides(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    for name, item in (("stick", "stick[glider={},equippable={slot:chest}]"), ("broken", "elytra[damage=431]"), ("not", "elytra[!glider]"), ("plain", "elytra")):
        ctx.ask(f"tp {ME} {y.rel(0.5, 20, 0.5)} 0 0")
        _hold(y, item, 1, "armor.chest")
        x, yy, z = ctx.abs_fpos(0.5, 19.5, 0.5)
        ctx.bot.send_move(x, yy, z, 0.0, 0.0, False)
        ctx.bot.send_player_command(6)
        ctx.step_ticks(1)
        y.check(name, _mine(y, "FallFlying"))
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)} 0 0")


def _survives(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    _hold(y, "stick[death_protection={death_effects:[{type:clear_all_effects},{type:apply_effects,effects:[{id:luck,duration:200}]}]}]", 2, "weapon.offhand")
    y.ask(f"effect give {ME} speed 100")
    ctx.bot.events.clear()
    y.ask(f"damage {ME} 100 generic")
    ctx.step_ticks(1)
    ctx.bot.drain(0.1)
    y.check("health", _mine(y, "Health"))
    y.check("effects", _effects(y))
    y.check("left", _mine(y, "equipment.offhand"))
    y.check("told", [e["status"] for e in ctx.bot.events if e["type"] == "entity_event" and e["status"] == 35])
    ctx.step_ticks(20)
    y.ask(f"damage {ME} 100 out_of_world")
    ctx.step_ticks(1)
    y.check("void", float(_mine(y, "Health").rstrip("f")) > 0)
    ctx.respawn_if_dead()
    _hold(y, "totem_of_undying[!death_protection]", 1, "weapon.offhand")
    y.ask(f"damage {ME} 100 generic")
    ctx.step_ticks(1)
    y.check("no_more", float(_mine(y, "Health").rstrip("f")) > 0)
    ctx.respawn_if_dead()


def _blocks(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    y.ask(f"summon husk {y.rel(0.5, 0, 3.5)} {{NoAI:1b,Tags:[foe],{FOE}}}")
    y.ask(f"summon husk {y.rel(0.5, 0, -3.5)} {{NoAI:1b,Tags:[back],{FOE}}}")
    item = "blocks_attacks={block_delay_seconds:0.5f,damage_reductions:[{base:1f,factor:0.5f}],item_damage:{threshold:2f,base:1f,factor:1f},block_sound:\"block.anvil.land\"},max_damage=50,damage=0,max_stack_size=1"
    _hold(y, f"stick[{item}]")
    ctx.bot.events.clear()
    _use(ctx, 14)
    hp = lambda: float(_mine(y, "Health").rstrip("f"))
    out = []
    for what in ("front", "back", "small", "magic"):
        y.ask(f"effect give {ME} instant_health 1 10")
        ctx.step_ticks(12)
        a = hp()
        kind = "magic" if what == "magic" else f"mob_attack by @e[tag={'back' if what == 'back' else 'foe'},limit=1]"
        y.ask(f"damage {ME} {1 if what == 'small' else 7} {kind}")
        ctx.step_ticks(1)
        out.append([what, round(a - hp(), 3), _held(y, ".components")])
    y.check("lost", out)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "anvil"))


def _plays(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    y.put(0, 0, 2, "jukebox")
    _hold(y, "stick[jukebox_playable=\"cat\"]", 3)
    ctx.bot.send_place(*ctx.abs_pos(0, 0, 2))
    ctx.step_ticks(2)
    y.check("jukebox", y.ask(f"data get block {y.rel(0, 0, 2)} RecordItem"))
    y.check("held", _held(y, ".count"))
    y.check("playing", ctx.get_block(0, 0, 2))
    y.put(0, 0, 2, "air")
    _hold(y, "music_disc_cat[!jukebox_playable]")
    y.put(0, 0, 2, "jukebox")
    ctx.bot.send_place(*ctx.abs_pos(0, 0, 2))
    ctx.step_ticks(2)
    y.check("no_disc", ctx.get_block(0, 0, 2))


def _adventure(ctx: ScenarioContext) -> None:
    y = _start(ctx, "adventure")
    y.put(2, 0, 2, "glass")
    y.put(-2, 0, 2, "ice")
    y.put(0, 0, 2, "gold_block")
    _hold(y, "stick[tool={default_mining_speed:1000f,rules:[]},can_break={blocks:\"glass\"}]")
    _dig(y, 2, 2)
    _dig(y, -2, 2)
    y.check("broken", [ctx.get_block(2, 0, 2), ctx.get_block(-2, 0, 2)])
    _hold(y, "dirt[can_place_on={blocks:\"gold_block\"}]", 5)
    ctx.bot.send_place(*ctx.abs_pos(0, 0, 2))
    ctx.step_ticks(1)
    ctx.bot.send_place(*ctx.abs_pos(-2, 0, 2))
    ctx.step_ticks(1)
    y.check("placed", [ctx.get_block(0, 1, 2), ctx.get_block(-2, 1, 2), _held(y, ".count")])
    ctx.ask(f"gamemode survival {ME}")


KEPT = {
    "chest": "chest[container=[{slot:2,item:{id:stone,count:3}}],custom_name='Box',lock={items:\"stick\"}]",
    "shulker": "shulker_box[container=[{slot:5,item:{id:apple,count:3}}],custom_name={text:\"Red\",color:\"red\"},lore=[\"x\"]]",
    "loot": "barrel[container_loot={loot_table:\"chests/simple_dungeon\",seed:5L}]",
    "nest": "bee_nest[bees=[{entity_data:{id:bee},ticks_in_hive:10,min_ticks_in_hive:2000}],block_state={honey_level:\"3\"}]",
    "head": "player_head[profile={name:\"Bob\",id:[I;1,2,3,4]},note_block_sound=\"entity.cow.ambient\"]",
    "banner": "white_banner[banner_patterns=[{pattern:stripe_top,color:red}],item_name=\"Flag\",custom_name=\"Mine\"]",
    "pot": "decorated_pot[pot_decorations=[brick,arms_up_pottery_sherd,brick,brick],container=[{slot:0,item:{id:stick}}]]",
    "sign": "oak_sign[block_entity_data={id:sign,front_text:{messages:[\"a\",\"\",\"\",\"\"]}}]",
    "command": "furnace[block_entity_data={id:furnace,cooking_time_spent:5s},custom_name=\"Oven\"]",
    "state": "oak_slab[block_state={type:\"top\"}]",
    "beacon": "beacon[custom_name=\"B\",custom_data={a:1}]",
}


def _keeps(name: str) -> Callable[[ScenarioContext], None]:
    def run(ctx: ScenarioContext) -> None:
        y = _start(ctx)
        _hold(y, KEPT[name])
        ctx.bot.send_place(*ctx.abs_pos(0, -1, 2))
        ctx.step_ticks(2)
        y.check("block", ctx.get_block(0, 0, 2))
        y.check("data", _tidy(y.ask(f"data get block {y.rel(0, 0, 2)}")[-1]))
        y.ask(f"loot spawn {y.rel(4.5, 0, 4.5)} mine {y.rel(0, 0, 2)} diamond_pickaxe[enchantments={{silk_touch:1}}]")
        ctx.step_ticks(1)
        y.check("drops", _tail(y.get("Item", "@e[type=item,limit=1,sort=nearest]")))
        ctx.ask(f"gamemode creative {ME}")
        ctx.ask(f"clear {ME}")

    return run


def _shoots(ctx: ScenarioContext) -> None:
    y = _start(ctx)
    _hold(y, "crossbow[charged_projectiles=[{id:arrow},{id:tipped_arrow,components:{potion_contents:{potion:poison}}},{id:firework_rocket}]]")
    _use(ctx, 1)
    y.check("flying", [y.count("arrow"), y.count("firework_rocket")])
    y.check("arrows", sorted(_tail(y.get("item", f"@e[type=arrow,limit=1,sort={s}]")) for s in ("nearest", "furthest")))
    y.check("empty", _held(y, ".components"))


def _creative(ctx: ScenarioContext) -> None:
    """What a client puts into its inventory by itself."""
    y = _start(ctx, "creative")
    ids = {n.removeprefix("minecraft:"): i for i, n in get_catalog().items_by_id.items()}

    def slot(item: str, parts: list[tuple[int, bytes]], count: int = 1) -> bytes:
        body = pack_varint(count) + pack_varint(ids[item]) + pack_varint(len(parts)) + pack_varint(0)
        for kind, value in parts:
            body += pack_varint(kind) + pack_varint(len(value)) + value
        return body

    text = lambda s: b"\x08" + struct.pack(">H", len(s)) + s.encode()
    for name, body in {
        "plain": slot("stone", [], 5),
        "named": slot("stone", [(5, text("Rock")), (8, pack_varint(2) + text("a") + text("b"))]),
        "potion": slot("potion", [(42, b"\x01" + pack_varint(5) + b"\x01" + struct.pack(">i", 255) + pack_varint(1) + pack_varint(23) + pack_varint(2) + pack_varint(100) + b"\x00\x01\x01\x00" + b"\x00")]),
        "rocket": slot("firework_rocket", [(60, pack_varint(3) + pack_varint(1) + pack_varint(2) + pack_varint(1) + struct.pack(">i", 5) + pack_varint(0) + b"\x01\x00")], 3),
        "sword": slot("diamond_sword", [(3, pack_varint(7)), (10, pack_varint(1) + pack_varint(5) + pack_varint(2))]),
        "horn": slot("goat_horn", [(52, b"\x01" + pack_varint(3))]),
        "box": slot("shulker_box", [(66, pack_varint(2) + pack_varint(0) + pack_varint(4) + pack_varint(ids["stone"]) + b"\x00\x00")]),
        "flag": slot("white_banner", [(63, pack_varint(1) + pack_varint(4) + pack_varint(14))]),
    }.items():
        ctx.bot._send_packet(SB_SET_CREATIVE_MODE_SLOT, struct.pack(">h", 36) + body)
        ctx.step_ticks(1)
        y.check(name, _held(y))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"components_{name}", category="components", description=f"Components of items: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("stacks", _stacks),
        make("digs", _digs),
        make("hits", _hits),
        make("eats", _eats),
        make("hungry", _hungry),
        make("drinks", _drinks),
        make("cools", _cools),
        make("wears", _wears),
        make("glides", _glides),
        make("survives", _survives),
        make("blocks", _blocks),
        make("plays", _plays),
        make("adventure", _adventure),
        make("shoots", _shoots),
        make("creative", _creative),
        *(make(f"keeps_{n}", _keeps(n)) for n in KEPT),
    ]
