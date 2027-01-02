"""Vibrations and who hears them: sculk sensors, shriekers and catalysts; and blocks that notice who
stands on them, falls on them or is inside them."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog

ME = "OracleA"
Act = Callable[[ScenarioContext], None]


def _sounds(ctx: ScenarioContext, start: int, skip: tuple[str, ...] = ()) -> list[str]:
    seen = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events[start:] if e["type"] == "sound"}
    return sorted(s for s in seen if not any(w in s for w in ("ambient", *skip)))


def _rel(ctx: ScenarioContext, x: float, y: float, z: float) -> str:
    return f"{ctx.ox + x} {ctx.oy + y} {ctx.oz + z}"


def _is(ctx: ScenarioContext, at: tuple[int, int, int], block: str) -> bool:
    return any("pass" in s.lower() for s in ctx.ask(f"execute if block {_rel(ctx, *at)} {block}"))


def _state(ctx: ScenarioContext, at: tuple[int, int, int], prop: str, values: list[str], block: str) -> str:
    return next((v for v in values if _is(ctx, at, f"{block}[{prop}={v}]")), "?")


POWERS = [str(n) for n in range(16)]
EAR = (0, 0, -3)


def _heard(ctx: ScenarioContext, at: tuple[int, int, int] = EAR) -> list[str]:
    """How often the last thing a sensor heard vibrates, and how strong it is."""
    last = ctx.ask(f"data get block {_rel(ctx, *at)} last_vibration_frequency")
    n = re.findall(r"-?\d+", last[-1])[-1] if last else "?"
    return [n, _state(ctx, at, "power", POWERS, "sculk_sensor")]


def _place(ctx: ScenarioContext, x: int, y: int, z: int, face: int = 1) -> None:
    ctx.bot.send_place(ctx.ox + x, ctx.oy + y, ctx.oz + z, face=face)


def _hold(item: str) -> Act:
    return lambda ctx: ctx.ask(f"item replace entity {ME} weapon.mainhand with {item}")


def _use_on(item: str, block: str, face: int = 1, at: tuple[int, int, int] = (0, 0, 2)) -> tuple[Act, Act]:
    def before(ctx: ScenarioContext) -> None:
        ctx.setblock(*at, block)
        _hold(item)(ctx)

    return before, lambda ctx: _place(ctx, *at, face=face)


def _command(line: str, before: str | None = None) -> tuple[Act, Act]:
    def fill(ctx: ScenarioContext, s: str) -> str:
        s = re.sub(r"\((-?[\d.]+),(-?[\d.]+),(-?[\d.]+)\)", lambda m: _rel(ctx, *(float(v) if "." in v else int(v) for v in m.groups())), s)
        return s

    def run(ctx: ScenarioContext, lines: str | None) -> None:
        for s in (lines or "").split(";;"):
            if s:
                ctx.ask(fill(ctx, s))

    return lambda ctx: run(ctx, before), lambda ctx: run(ctx, line)


def _listen(table: dict[str, tuple[Act, Act]], settle: int = 3, wait: int = 22, skip: tuple[str, ...] = ()) -> Act:
    def run(ctx: ScenarioContext) -> None:
        ctx.ask("gamerule doTileDrops false")
        ctx.ask("gamerule doMobLoot false")
        for name, (before, act) in table.items():
            ctx.ask(f"clear {ME}")
            ctx.fill(-3, 0, 1, 3, 4, 5, "air")
            ctx.ask("kill @e[type=!player]")
            ctx.ask(f"tp {ME} {_rel(ctx, 0.5, 0, 0.5)} 0 0")
            # Until the dead are gone.
            ctx.step_ticks(22)
            before(ctx)
            ctx.step_ticks(settle)
            ctx.setblock(*EAR, "air")
            ctx.setblock(*EAR, "sculk_sensor")
            ctx.step_ticks(1)
            start = len(ctx.bot.events)
            act(ctx)
            ctx.step_ticks(wait)
            ctx.bot.drain(0.1)
            ctx.record_check(name, [*_heard(ctx), *_sounds(ctx, start, skip)])
            if ctx.bot.open_window_id:
                ctx.bot.send_container_close(ctx.bot.open_window_id)
                ctx.bot.open_window_id = 0
            # Ticks of a sensor wait for the next one in its place.
            ctx.setblock(*EAR, "air")
            ctx.step_ticks(20)

    return run


BLOCKS = {
    "nothing": (lambda ctx: None, lambda ctx: None),
    "lever_on": _use_on("air", "lever[face=floor]"),
    "lever_off": _use_on("air", "lever[face=floor,powered=true]"),
    "button": _use_on("air", "oak_button[face=floor]"),
    "door": _use_on("air", "spruce_door"),
    "trapdoor": _use_on("air", "cherry_trapdoor[open=true]"),
    "gate": _use_on("air", "bamboo_fence_gate"),
    "note": _use_on("air", "note_block"),
    "cake": _use_on("air", "cake"),
    "candle": _use_on("flint_and_steel", "candle"),
    "candle_out": _use_on("air", "candle[lit=true]"),
    "fire": _use_on("flint_and_steel", "netherrack"),
    "fire_charge": _use_on("fire_charge", "netherrack"),
    "composter": _use_on("cake", "composter"),
    "pot": _use_on("stick", "decorated_pot"),
    "pot_full": _use_on("air", "decorated_pot"),
    "flower_pot": _use_on("poppy", "flower_pot"),
    "flower_out": _use_on("air", "potted_poppy"),
    "jukebox": _use_on("music_disc_cat", "jukebox"),
    "lectern": _use_on("writable_book", "lectern"),
    "pumpkin": _use_on("shears", "pumpkin", 2),
    "anchor": _use_on("glowstone", "respawn_anchor"),
    "daylight": _use_on("air", "daylight_detector"),
    "berries": _use_on("air", "sweet_berry_bush[age=3]"),
    "vines": _use_on("air", "cave_vines[berries=true]"),
    "repeater": _use_on("air", "repeater"),
    "honey": _use_on("shears", "beehive[honey_level=5]"),
    "honey_bottle": _use_on("glass_bottle", "beehive[honey_level=5]"),
    "bell": _use_on("air", "bell", 2),
    "strip": _use_on("iron_axe", "oak_log"),
    "path": _use_on("iron_shovel", "grass_block"),
    "till": _use_on("iron_hoe", "dirt"),
    "wax": _use_on("honeycomb", "copper_block"),
    "bone_meal": _use_on("bone_meal", "wheat"),
    "sign": _use_on("red_dye", 'oak_sign[rotation=8]{front_text:{messages:["a","","",""]}}'),
    "cauldron_fill": _use_on("water_bucket", "cauldron"),
    "cauldron_empty": _use_on("bucket", "water_cauldron[level=3]"),
    "cauldron_bottle": _use_on("glass_bottle", "water_cauldron[level=3]"),
    "campfire": _use_on("beef", "campfire"),
    "campfire_out": _use_on("iron_shovel", "campfire"),
    "stone": _use_on("stone", "stone"),
    "wool": _use_on("white_wool", "stone"),
    "carpet": _use_on("white_carpet", "stone"),
    "chest": _use_on("air", "chest"),
    "barrel": _use_on("air", "barrel"),
    "workbench": _use_on("air", "crafting_table"),
    "armor_stand": _use_on("armor_stand", "stone"),
    "minecart": _use_on("minecart", "rail"),
    "frame": _use_on("item_frame", "stone"),
    "painting": _use_on("painting", "stone", 2),
    "egg": _use_on("pig_spawn_egg", "stone"),
    "crystal": _use_on("end_crystal", "obsidian"),
}

WORLD = {
    "destroy": _command("setblock (0,0,3) air destroy", "setblock (0,0,3) stone"),
    "destroy_wool": _command("setblock (0,0,3) air destroy", "setblock (0,0,3) white_wool"),
    "setblock": _command("setblock (0,0,3) stone"),
    "piston": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) piston[facing=up]"),
    "piston_back": _command("setblock (1,0,3) air", "setblock (1,0,3) redstone_block;;setblock (0,0,3) sticky_piston[facing=up]"),
    "door": _command("setblock (1,0,3) redstone_block", "setblock (0,1,3) iron_door[half=upper];;setblock (0,0,3) iron_door[half=lower]"),
    "door_shut": _command("setblock (1,0,3) air", "setblock (1,0,3) redstone_block;;setblock (0,0,3) oak_door[half=lower];;setblock (0,1,3) oak_door[half=upper]"),
    "trapdoor": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) copper_trapdoor"),
    "gate": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) oak_fence_gate"),
    "note": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) note_block"),
    "bell": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) bell"),
    "dispenser_empty": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) dispenser[facing=up]"),
    "dispenser_arrow": _command("setblock (1,0,3) redstone_block", 'setblock (0,0,3) dispenser[facing=up]{Items:[{Slot:0b,id:"arrow",count:1}]}'),
    "dispenser_water": _command("setblock (1,0,3) redstone_block", 'setblock (0,0,3) dispenser[facing=up]{Items:[{Slot:0b,id:"water_bucket",count:1}]}'),
    "tnt": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) tnt"),
    "lightning": _command("summon lightning_bolt (0,0,4)"),
    "explosion": _command("summon creeper (0,0,4) {ignited:1b,Fuse:1s,ExplosionRadius:0b,NoAI:0b}"),
    "copper": _command("setblock (1,0,3) redstone_block", "setblock (0,0,3) copper_bulb"),
    "dripleaf": _command("tp OracleA (0.5,0.9375,3.5)", "setblock (0,0,3) big_dripleaf"),
}

COW = "summon cow (0,0,3) {NoAI:1b,Silent:1b}"

ENTITIES = {
    "standing": _command("", COW),
    "hurt": _command("damage @e[type=cow,limit=1] 1", COW),
    "killed": _command("kill @e[type=cow]", COW),
    "item_lands": _command('summon item (0,2,3) {Item:{id:"stick",count:1}}'),
    "wool_lands": _command('summon item (0,2,3) {Item:{id:"white_wool",count:1}}'),
    "item_lies": _command('summon item (0,0,3) {Item:{id:"stick",count:1}}'),
    "arrow_lands": _command("summon arrow (0,2,3)"),
    "snowball_lands": _command("summon snowball (0,2,3)"),
    "sand_lands": _command("summon falling_block (0.5,2,3.5) {BlockState:{Name:sand},Time:1}"),
    "cow_lands": _command("summon cow (0,2,3) {Silent:1b}"),
    "stand_hit": _command("damage @e[type=armor_stand,limit=1] 1 player_attack by OracleA", "summon armor_stand (0,0,3)"),
    "orb": _command("summon experience_orb (0,2,3)"),
    "boat_lands": _command("summon oak_boat (0,2,3)"),
    "armor": _command("item replace entity OracleA armor.head with iron_helmet"),
    "armor_off": _command("item replace entity OracleA armor.head with air", "item replace entity OracleA armor.head with iron_helmet"),
    "pumpkin_worn": _command("item replace entity OracleA armor.head with stone"),
    "held": _command("item replace entity OracleA weapon.mainhand with iron_sword"),
    "cow_armored": _command("item replace entity @e[type=zombie,limit=1] armor.head with iron_helmet", "summon zombie (0,0,3) {NoAI:1b,Silent:1b,equipment:{head:{id:stone}}}"),
    "teleported": _command("tp OracleA (1.5,0,0.5)"),
    "mount": _command("ride OracleA mount @e[type=pig,limit=1]", "summon pig (0,0,3) {NoAI:1b,Silent:1b,equipment:{saddle:{id:saddle}}}"),
    "own_hurt": _command("damage OracleA 1"),
}


def _use(item: str, setup: str | None = None) -> tuple[Act, Act]:
    def before(ctx: ScenarioContext) -> None:
        if setup:
            _command(setup)[1](ctx)
        _hold(item)(ctx)

    return before, lambda ctx: ctx.bot.send_use_item(0, 0.0, 60.0)


def _on_mob(item: str, mob: str, nbt: str = "") -> tuple[Act, Act]:
    def before(ctx: ScenarioContext) -> None:
        ctx.ask(f"summon {mob} {_rel(ctx, 0.5, 0, 2.5)} {{NoAI:1b,Silent:1b{',' + nbt if nbt else ''}}}")
        _hold(item)(ctx)

    def act(ctx: ScenarioContext) -> None:
        eid = next(i for i, e in ctx.bot.entities.items() if e["type"].endswith(f":{mob}"))
        ctx.bot.send_interact(eid, action=0)

    return before, act


def _steps(sneak: bool, floor: str) -> tuple[Act, Act]:
    def before(ctx: ScenarioContext) -> None:
        ctx.fill(-2, -1, -1, 2, -1, 3, floor)

    def act(ctx: ScenarioContext) -> None:
        ctx.bot.send_player_input(0x20 if sneak else 0)
        # To and fro, as far from the ear as before: nobody knows after how much of the way a step falls.
        for i in range(1, 13):
            ctx.bot.send_move(ctx.ox + 0.5 + i % 2 * 0.2, ctx.oy, ctx.oz + 0.5, 0.0, 0.0, True)
        ctx.bot.send_player_input(0)

    return before, act


def _jump(ctx: ScenarioContext) -> None:
    for dy, ground in ((0.42, False), (0.75, False), (1.0, False), (0.6, False), (0.0, True)):
        ctx.bot.send_move(ctx.ox + 0.5, ctx.oy + dy, ctx.oz + 0.5, 0.0, 0.0, ground)


HANDS = {
    "walk": _steps(False, "stone"),
    "sneak": _steps(True, "stone"),
    "walk_wool": _steps(False, "white_wool"),
    "jump": (lambda ctx: None, _jump),
    "snowball": _use("snowball"),
    "horn": _use('goat_horn[instrument="ponder_goat_horn"]'),
    "helmet": _use("iron_helmet"),
    "fishing": _use("fishing_rod"),
    "bucket": _use("water_bucket"),
    "feed": _on_mob("wheat", "cow"),
    "shear": _on_mob("shears", "sheep"),
    "milk": _on_mob("bucket", "cow"),
    "name": _on_mob('name_tag[custom_name="Bo"]', "cow"),
    "lead": _on_mob("lead", "cow"),
    "saddle": _on_mob("saddle", "pig"),
    "ride": _on_mob("air", "pig", "equipment:{saddle:{id:saddle}}"),
    "nothing_to_do": _on_mob("stick", "cow"),
}


# ---------------------------------------------------------------------------------------------
# Sensors
# ---------------------------------------------------------------------------------------------


def _timeline(kind: str, dist: int, nbt: str = "", front: Act | None = None) -> Act:
    """Phase and power of a sensor for every tick after a block breaks some way off."""

    def run(ctx: ScenarioContext) -> None:
        at = (0, 0, 4 - dist)
        ctx.ask("gamerule doTileDrops false")
        ctx.setblock(*at, f"{kind}{nbt}")
        ctx.setblock(0, 0, 4, "stone")
        if front:
            front(ctx)
        ctx.step_ticks(3)
        ctx.bot.events.clear()
        ctx.ask(f"setblock {_rel(ctx, 0, 0, 4)} air destroy")
        line, last = [], None
        for t in range(50):
            now = [_state(ctx, at, "sculk_sensor_phase", ["inactive", "active", "cooldown"], kind), _state(ctx, at, "power", POWERS, kind)]
            if now != last:
                line.append([t, *now])
                last = now
            ctx.step_ticks(1)
        ctx.record_check("line", line)
        ctx.record_check("data", ctx.ask(f"data get block {_rel(ctx, *at)}"))
        ctx.bot.drain(0.1)
        ctx.record_check("sounds", _sounds(ctx, 0))
        vibration = [[e["x"] - ctx.ox, e["y"] - ctx.oy, e["z"] - ctx.oz, e["count"]] for e in ctx.bot.events if e["type"] == "particles"]
        ctx.record_check("particles", vibration)

    return run


def _out_of_the_way(ctx: ScenarioContext) -> None:
    ctx.ask(f"tp {ME} {_rel(ctx, 0.5, 4, 14.5)}")


def _wool_between(ctx: ScenarioContext) -> None:
    ctx.fill(-1, 0, 2, 1, 2, 2, "white_wool")


def _on_the_way(ctx: ScenarioContext) -> None:
    ctx.setblock(*EAR, "sculk_sensor")
    ctx.setblock(0, 0, 2, "stone")
    ctx.step_ticks(2)
    ctx.ask(f"setblock {_rel(ctx, 0, 0, 2)} air destroy")
    for i in range(3):
        ctx.record_check(f"tick_{i}", re.sub(r"tick: \d+", "tick: (now)", " ".join(ctx.ask(f"data get block {_rel(ctx, *EAR)}"))))
        ctx.step_ticks(1)


def _calibrated(ctx: ScenarioContext) -> None:
    out = []
    for signal in (0, 12, 13):
        ctx.setblock(0, 0, 0, "calibrated_sculk_sensor[facing=south]")
        ctx.setblock(0, 0, -1, "air")
        if signal:
            # Wire that far from its source is that strong.
            ctx.fill(1, 0, -1, 15 - signal, 0, -1, "redstone_wire[east=side,west=side]")
            ctx.setblock(15 - signal + 1, 0, -1, "redstone_block")
            ctx.setblock(0, 0, -1, "redstone_wire[east=side,west=side]")
        ctx.setblock(0, 0, 4, "stone")
        ctx.step_ticks(25)
        ctx.ask(f"setblock {_rel(ctx, 0, 0, 4)} air destroy")
        ctx.step_ticks(7)
        out.append([signal, _state(ctx, (0, 0, 0), "power", POWERS, "calibrated_sculk_sensor")])
        ctx.step_ticks(30)
        ctx.fill(0, 0, -1, 8, 0, -1, "air")
    ctx.record_check("heard", out)


def _comparator(ctx: ScenarioContext) -> None:
    ctx.ask("gamerule doTileDrops false")
    ctx.setblock(0, 0, 0, "sculk_sensor")
    ctx.setblock(1, 0, 0, "comparator[facing=west]")
    ctx.setblock(2, 0, 0, "redstone_wire")
    ctx.setblock(0, 0, 3, "stone")
    ctx.step_ticks(3)
    ctx.ask(f"setblock {_rel(ctx, 0, 0, 3)} air destroy")
    line, last = [], None
    for t in range(46):
        now = _state(ctx, (2, 0, 0), "power", POWERS, "redstone_wire")
        if now != last:
            line.append([t, now])
            last = now
        ctx.step_ticks(1)
    ctx.record_check("wire", line)


def _resonance(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 0, 0, "sculk_sensor")
    ctx.setblock(1, 0, 0, "amethyst_block")
    ctx.setblock(7, 0, 0, "sculk_sensor")
    ctx.setblock(-3, 0, 0, "stone")
    ctx.step_ticks(3)
    ctx.bot.events.clear()
    ctx.ask(f"setblock {_rel(ctx, -3, 0, 0)} air destroy")
    ctx.step_ticks(20)
    ctx.bot.drain(0.1)
    ctx.record_check("near", _heard(ctx, (0, 0, 0)))
    ctx.record_check("far", _heard(ctx, (7, 0, 0)))
    ctx.record_check("sounds", [[get_catalog().sound_name(e["sound"]), e["pitch"]] for e in ctx.bot.events if e["type"] == "sound" and "resonate" in get_catalog().sound_name(e["sound"])])


def _stuck(ctx: ScenarioContext) -> None:
    """An item a block was put on gets out of it unheard, and one that falls does not."""
    for name, at, more in (("stuck", (0.3, 0, -2.65), 8), ("falls", (1.5, 3, -2.5), 20)):
        ctx.ask("kill @e[type=!player]")
        ctx.setblock(*EAR, "air")
        ctx.step_ticks(22)
        if name == "falls":
            ctx.setblock(*EAR, "sculk_sensor")
        ctx.ask(f"summon item {_rel(ctx, *at)} {{Item:{{id:chicken}},PickupDelay:999}}")
        if name == "stuck":
            ctx.step_ticks(12)
            ctx.setblock(*EAR, "sculk_sensor")
        ctx.step_ticks(more)
        ctx.record_check(name, _heard(ctx))


def _stepped_on(ctx: ScenarioContext) -> None:
    ctx.ask("gamerule doMobLoot false")
    ctx.setblock(2, 0, 2, "sculk_sensor")
    ctx.ask(f"summon cow {_rel(ctx, 2.5, 0.5, 2.5)} {{NoAI:0b,Silent:1b,active_effects:[{{id:slowness,amplifier:9b,duration:-1}}]}}")
    ctx.step_ticks(12)
    ctx.record_check("cow", _heard(ctx, (2, 0, 2)))
    ctx.ask("kill @e[type=cow]")
    ctx.step_ticks(50)
    ctx.ask("kill @e[type=!player]")
    ctx.bot.send_player_input(0x20)
    ctx.ask(f"tp {ME} {_rel(ctx, 2.5, 0.5, 2.5)}")
    ctx.step_ticks(12)
    ctx.record_check("sneaking", _heard(ctx, (2, 0, 2)))
    ctx.bot.send_player_input(0)


def _avoided(ctx: ScenarioContext) -> None:
    ctx.ask(f"advancement revoke {ME} everything")
    ctx.setblock(0, 0, -3, "sculk_sensor")
    ctx.step_ticks(5)
    _steps(True, "stone")[1](ctx)
    ctx.step_ticks(5)
    ctx.record_check("avoided", ctx.ask(f"execute if entity @a[name={ME},advancements={{minecraft:adventure/avoid_vibration=true}}]"))


# ---------------------------------------------------------------------------------------------
# Shriekers and catalysts
# ---------------------------------------------------------------------------------------------

CRY = (3, 0, 0)


def _shriek(summons: bool, difficulty: str) -> Act:
    def run(ctx: ScenarioContext) -> None:
        ctx.ask(f"difficulty {difficulty}")
        ctx.setblock(*CRY, f"sculk_shrieker[can_summon={str(summons).lower()}]")
        ctx.setblock(0, 0, -2, "sculk_sensor")
        ctx.step_ticks(3)
        for i in range(3):
            ctx.bot.events.clear()
            _jump(ctx)
            line, last = [], None
            for t in range(0, 120, 2):
                now = _is(ctx, CRY, "sculk_shrieker[shrieking=true]")
                if now != last:
                    line.append([t, now])
                    last = now
                ctx.step_ticks(2)
            ctx.bot.drain(0.1)
            ctx.record_check(f"line_{i}", line)
            ctx.record_check(f"sounds_{i}", _sounds(ctx, 0))
            ctx.record_check(f"events_{i}", [e["event_id"] for e in ctx.bot.events if e["type"] == "level_event"])
            ctx.record_check(f"data_{i}", ctx.ask(f"data get block {_rel(ctx, *CRY)} warning_level"))
            ctx.record_check(f"tracker_{i}", ctx.ask(f"data get entity {ME} warden_spawn_tracker.warning_level"))
            ctx.record_check(f"darkness_{i}", ctx.ask(f"execute if entity @a[name={ME},nbt={{active_effects:[{{id:\"minecraft:darkness\",amplifier:0b,show_particles:0b}}]}}]"))
            ctx.step_ticks(100)

    return run


def _catalyst(ctx: ScenarioContext) -> None:
    ctx.ask("difficulty normal")
    ctx.fill(-6, -1, -6, 6, -1, 6, "deepslate")
    ctx.fill(-6, -2, -6, 6, -2, 6, "deepslate")
    ctx.setblock(0, 0, 0, "sculk_catalyst")
    ctx.ask(f"tp {ME} {_rel(ctx, 5.5, 0, 5.5)}")
    ctx.summon("enderman", 3, 0, 0, "{NoAI:1b,Silent:1b}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    ctx.ask("kill @e[type=enderman]")
    line, last = [], None
    for t in range(14):
        now = _is(ctx, (0, 0, 0), "sculk_catalyst[bloom=true]")
        if now != last:
            line.append([t, now])
            last = now
        ctx.step_ticks(1)
    ctx.record_check("bloom", line)
    ctx.step_ticks(80)
    ctx.bot.drain(0.1)
    ctx.record_check("sounds", _sounds(ctx, 0, ("enderman",)))
    ctx.record_check("sculk", any(_is(ctx, (x, -1, z), "sculk") for x in range(1, 6) for z in range(-2, 3)))
    ctx.record_check("veins", ctx.ask(f"data get block {_rel(ctx, 0, 0, 0)} cursors")[:0])
    ctx.record_check("no_orbs", ctx.ask("execute if entity @e[type=experience_orb]"))
    ctx.step_ticks(400)
    ctx.record_check("done", ctx.ask(f"data get block {_rel(ctx, 0, 0, 0)}"))


def _charge(ctx: ScenarioContext) -> None:
    """A cursor put there by hand."""
    ctx.fill(-6, -1, -6, 6, -1, 6, "deepslate")
    ctx.setblock(0, 0, 0, f"sculk_catalyst{{cursors:[{{pos:[I;{ctx.ox + 2},{ctx.oy},{ctx.oz}],charge:40}}]}}")
    ctx.record_check("before", ctx.ask(f"data get block {_rel(ctx, 0, 0, 0)} cursors[0].charge"))
    ctx.step_ticks(1)
    ctx.record_check("vein", [d for d in ("down", "north", "south", "east", "west", "up") if _is(ctx, (2, 0, 0), f"sculk_vein[{d}=true]")])
    ctx.record_check("data", ctx.ask(f"data get block {_rel(ctx, 0, 0, 0)} cursors[0].decay_delay"))
    ctx.step_ticks(3)
    ctx.record_check("sculk", _is(ctx, (2, -1, 0), "sculk"))


# ---------------------------------------------------------------------------------------------
# Touch
# ---------------------------------------------------------------------------------------------

ITEM = 'summon item (0,0.2,3) {Item:{id:"stick",count:1},PickupDelay:32767}'


def _pressed(block: str, act: str, prop: str = "powered", values: tuple[str, ...] = ("true", "false"), wait: int = 6, more: str = "", y: int = 0) -> Act:
    """State of a block some ticks after something came, and after it has gone."""

    def run(ctx: ScenarioContext) -> None:
        ctx.fill(-1, -1, 2, 1, -1, 4, "stone")
        if more:
            _command(more)[1](ctx)
        ctx.setblock(0, y, 3, block)
        name = block.split("[")[0]
        ctx.step_ticks(3)
        ctx.bot.events.clear()
        _command(act)[1](ctx)
        ctx.step_ticks(wait)
        ctx.bot.drain(0.1)
        ctx.record_check("there", [_state(ctx, (0, y, 3), prop, list(values), name), _sounds(ctx, 0, ("item.armor",))])
        ctx.ask("kill @e[type=!player]")
        ctx.ask(f"tp {ME} {_rel(ctx, 0.5, 0, 0.5)}")
        ctx.bot.events.clear()
        ctx.step_ticks(45)
        ctx.bot.drain(0.1)
        ctx.record_check("gone", [_state(ctx, (0, y, 3), prop, list(values), name), _sounds(ctx, 0)])

    return run


PIG = "summon pig (0.5,0,3.5) {NoAI:1b,Silent:1b}"
FALLS = "summon cow (0.5,6,3.5) {Silent:1b}"
EGGS = ("1", "2", "3", "4")

TOUCH = {
    "oak_plate_item": _pressed("oak_pressure_plate", ITEM),
    "stone_plate_item": _pressed("stone_pressure_plate", ITEM),
    "stone_plate_pig": _pressed("stone_pressure_plate", PIG),
    "stone_plate_player": _pressed("stone_pressure_plate", f"tp {ME} (0.5,0,3.5)"),
    "gold_plate_items": _pressed("light_weighted_pressure_plate", ";;".join([ITEM.replace("0,0.2", f"0.{n}5,0.2").replace('"stick",count:1', f'"stick",count:{n}') for n in (2, 4, 6)]), "power", tuple(POWERS)),
    "iron_plate_items": _pressed("heavy_weighted_pressure_plate", ";;".join([ITEM.replace("0,0.2", f"0.{n}5,0.2").replace('"stick",count:1', f'"stick",count:{n}') for n in (2, 4, 6)]), "power", tuple(POWERS)),
    "plate_bat": _pressed("oak_pressure_plate", "summon bat (0.5,0,3.5) {NoAI:1b,Silent:1b}"),
    "plate_arrow": _pressed("birch_pressure_plate", "summon arrow (0.5,1,3.5)"),
    "tripwire_item": _pressed("tripwire", ITEM, more="setblock (-1,0,3) tripwire_hook[facing=east,attached=true];;setblock (1,0,3) tripwire_hook[facing=west,attached=true];;setblock (-2,0,3) stone;;setblock (2,0,3) stone"),
    "button_arrow": _pressed("oak_button[face=floor]", "summon arrow (0.5,1,3.5)"),
    "stone_button_arrow": _pressed("stone_button[face=floor]", "summon arrow (0.5,1,3.5)"),
    "ore_pig": _pressed("redstone_ore", "summon pig (0.5,1,3.5) {Silent:1b}", "lit"),
    "dripleaf_pig": _pressed("big_dripleaf", "summon pig (0.5,1,3.5) {Silent:1b}", "tilt", ("none", "unstable", "partial", "full"), 40),
    "dripleaf_item": _pressed("big_dripleaf", "summon item (0.5,1.2,3.5) {Item:{id:stick,count:1}}", "tilt", ("none", "unstable", "partial", "full"), 12),
}


def _changes(name: str, block: str, act: str, wanted: list[str], wait: int = 30, more: str = "", tries: int = 1) -> Act:
    """Which of some blocks it is afterwards."""

    def run(ctx: ScenarioContext) -> None:
        ctx.fill(-1, -1, 2, 1, -1, 4, "stone")
        for _ in range(tries):
            if more:
                _command(more)[1](ctx)
            _command(f"setblock (0,0,3) {block}" if not block.startswith("(") else "setblock " + block)[1](ctx)
            ctx.step_ticks(2)
            _command(act)[1](ctx)
            ctx.step_ticks(wait)
            ctx.ask("kill @e[type=!player]")
        at = (0, 0, 3) if not block.startswith("(") else (0, -1, 3)
        ctx.record_check(name, next((b for b in wanted if _is(ctx, at, b)), "?"))

    return run


CHANGES = {
    "farmland_cow": _changes("block", "(0,-1,3) farmland[moisture=7]", FALLS, ["farmland", "dirt"]),
    "farmland_chicken": _changes("block", "(0,-1,3) farmland[moisture=7]", "summon item (0.5,6,3.5) {Item:{id:stick,count:1}}", ["farmland", "dirt"]),
    "lily_boat": _changes("block", "lily_pad", "summon oak_boat (0.5,0.3,3.5)", ["lily_pad", "air"], 12, "setblock (0,-1,3) water"),
    "crops_ravager": _changes("block", "wheat[age=7]", "summon ravager (0.5,0,3.5) {Silent:1b,NoAI:0b}", ["wheat", "air"], 6, "setblock (0,-1,3) farmland"),
    "cauldron_fire": _changes("block", "water_cauldron[level=3]", "summon zombie (0.5,0.5,3.5) {Silent:1b,Fire:200s,equipment:{head:{id:stone}}}", ["water_cauldron[level=3]", "water_cauldron[level=2]", "water_cauldron[level=1]", "cauldron"], 6),
    "snow_fire": _changes("block", "powder_snow", "summon zombie (0.5,0.5,3.5) {Silent:1b,Fire:200s,equipment:{head:{id:stone}}}", ["powder_snow", "air"], 6),
}


def _trodden(ctx: ScenarioContext) -> None:
    """Eggs do not last under a herd."""
    ctx.setblock(0, 0, 3, "turtle_egg[eggs=1]")
    ctx.bot.events.clear()
    for _ in range(12):
        for _ in range(4):
            ctx.summon("cow", 0.5, 2, 3.5, "{Silent:1b}")
        ctx.step_ticks(20)
        ctx.ask("kill @e[type=!player]")
        if not _is(ctx, (0, 0, 3), "turtle_egg"):
            break
    ctx.bot.drain(0.1)
    ctx.record_check("gone", not _is(ctx, (0, 0, 3), "turtle_egg"))
    ctx.record_check("sound", [s for s in _sounds(ctx, 0) if "egg" in s])


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Act, **kw) -> Scenario:
        return Scenario(id=name, category="sculk", description=f"Sculk: {name.replace('_', ' ')}", run_fn=run, **kw)

    out = [
        make("sculk_hears_blocks", _listen(BLOCKS)),
        make("sculk_hears_world", _listen(WORLD)),
        make("sculk_hears_entities", _listen(ENTITIES)),
        make("sculk_hears_hands", _listen(HANDS)),
        make("sculk_near", _timeline("sculk_sensor", 1)),
        make("sculk_some_way", _timeline("sculk_sensor", 5)),
        make("sculk_edge", _timeline("sculk_sensor", 8)),
        make("sculk_too_far", _timeline("sculk_sensor", 9)),
        make("sculk_under_water", _timeline("sculk_sensor", 3, "[waterlogged=true]", _out_of_the_way)),
        make("sculk_behind_wool", _timeline("sculk_sensor", 5, "", _wool_between)),
        make("sculk_calibrated", _timeline("calibrated_sculk_sensor", 6, "[facing=south]")),
        make("sculk_on_the_way", _on_the_way),
        make("sculk_calibrated_to", _calibrated),
        make("sculk_comparator", _comparator),
        make("sculk_resonance", _resonance),
        make("sculk_stuck_item", _stuck),
        make("sculk_stepped_on", _stepped_on),
        make("sculk_avoided", _avoided),
        make("sculk_shriek", _shriek(True, "normal")),
        make("sculk_shriek_only", _shriek(False, "normal")),
        make("sculk_shriek_peaceful", _shriek(True, "peaceful")),
        make("sculk_catalyst", _catalyst),
        make("sculk_charge", _charge),
        make("touch_trodden_eggs", _trodden),
    ]
    out += [make(f"touch_{k}", v) for k, v in {**TOUCH, **CHANGES}.items()]
    return out
