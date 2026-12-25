"""Blocks that work by themselves: hoppers, droppers, dispensers, crafters, furnaces, brewing stands, beacons,
conduits, jukeboxes and spawners. Each case builds something with commands (`~` is the arena), lets time pass
and reads the result back: block entity data, blocks, entities, and the sounds and level events of the client."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import DEFAULT_GAMERULES, Scenario, ScenarioContext
from harness.packet_view import View

ITEMS = "execute as @e[type=item,distance=..40] run data get entity @s Item"
MOBS = "execute as @e[type=!item,type=!player,distance=..40] run data get entity @s Pos"
FIREWORK_LAUNCH = 549
EVENTS = ("sound", "level_event", "block_event")

Case = tuple[list[str], list[Any], list[str]]


def _ask(ctx: ScenarioContext, line: str) -> list[str]:
    """Answers without what the harness asks for itself while stepping."""
    return sorted(x for x in ctx.ask(line) if "commands.tick" not in x and "commands.time" not in x)


def _entities(ctx: ScenarioContext, line: str) -> list[str]:
    """Entities by name with rounded positions."""
    out = []
    for x in _ask(ctx, line):
        name = re.search(r"commands\.data\.entity\.query\(([^\[{]*)", x)
        num = [float(v) for v in re.findall(r"(-?\d+(?:\.\d+)?(?:E-?\d+)?)d", x)]
        rel = [round(v - o, 1) + 0.0 for v, o in zip(num, (ctx.ox, ctx.oy, ctx.oz))]
        out.append(f"{name.group(1).strip(' ,') if name else x} {rel}")
    return sorted(out)


def _events(seen: dict[str, Any]) -> list[Any]:
    got = [e for e in seen.get("events", []) if e[0] in EVENTS]
    for e in got:
        if e[:2] == ["sound", FIREWORK_LAUNCH]:
            # It has moved a random hair's breadth, and sounds are placed in eighths of a block.
            e[3] = [round(v * 2) / 2 for v in e[3]]
    return sorted(got, key=str)


def _make(name: str, case: Case, events: bool = True, gamerules: dict[str, str] | None = None) -> Scenario:
    setup, steps, watch = case

    def run(ctx: ScenarioContext) -> None:
        here = f"execute positioned {ctx.ox} {ctx.oy} {ctx.oz} run "
        view = View(ctx.bot, {ctx.bot.entity_id: "A"})
        view.center = (ctx.ox, ctx.oy, ctx.oz)
        ctx.ask(f"gamemode creative {ctx.bot.username}")
        ctx.ask(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 6.5} 0 0")
        # Some things happen every 80th tick.
        ctx.step_ticks((-(ctx._query_gametime() or 0)) % 80)
        for line in setup:
            ctx.ask(here + line)
        ctx.bot.drain(0.15)
        view.take()
        for i, step in enumerate(steps):
            ticks, before = step if isinstance(step, tuple) else (step, [])
            for line in before:
                ctx.ask(here + line)
            ctx.step_ticks(ticks)
            ctx.bot.drain(0.04)
            seen = view.take()
            got: dict[str, Any] = {}
            for w in watch:
                got[w] = _entities(ctx, here + w) if w == MOBS else _ask(ctx, here + w)
            if events:
                got["events"] = _events(seen)
            got["blocks"] = seen.get("blocks", {})
            view.take()
            ctx.record_check(f"after_{i}_{ticks}t", got)

    return Scenario(
        id=f"machine_{name}",
        category="machines",
        description=f"Machine: {name}",
        run_fn=run,
        gamerules={**DEFAULT_GAMERULES, "randomTickSpeed": "0", **(gamerules or {})},
    )


def at(x: int, y: int = 0, z: int = 0, path: str = "Items") -> str:
    return f"data get block ~{x} ~{y} ~{z} {path}".strip()


def put(x: int, y: int, z: int, block: str) -> str:
    return f"setblock ~{x} ~{y} ~{z} {block}"


def box(*items: str) -> str:
    """Item list NBT from `slot item count`."""
    l = [i.split() for i in items]
    return "{Items:[" + ",".join(f'{{Slot:{s}b,id:"{i}",count:{c}}}' for s, i, c in l) + "]}"


CASES: dict[str, Case] = {
    # Hoppers -------------------------------------------------------------------------------------
    "hopper_chain": (
        [put(0, 2, 0, "chest" + box("0 cobblestone 5", "3 dirt 2")), put(0, 1, 0, "hopper[facing=east]"), put(1, 1, 0, "hopper[facing=down]"),
         put(1, 0, 0, "barrel")],
        [1, 1, 6, 1, 1, 7, 8, 30, 30],
        [at(0, 2), at(0, 1, 0, ""), at(1, 1, 0, ""), at(1, 0)],
    ),
    "hopper_furnace_sides": (
        [put(0, 0, 0, "furnace"), put(0, 1, 0, "hopper" + box("0 raw_iron 2", "1 coal 2")),
         put(1, 0, 0, "hopper[facing=west]" + box("0 stick 1", "1 coal 2", "2 raw_gold 1")), put(0, -1, 0, "hopper")],
        [2, 10, 20, 180, 30],
        [at(0, 0, 0, ""), at(0, 1), at(1), at(0, -1)],
    ),
    "hopper_double_chest": (
        [put(0, 1, 0, "chest[facing=north,type=left]" + box("26 dirt 3")), put(1, 1, 0, "chest[facing=north,type=right]" + box("0 stone 2")),
         put(0, 0, 0, "hopper"), put(3, 1, 0, "chest[facing=north,type=left]"), put(4, 1, 0, "chest[facing=north,type=right]"),
         put(3, 2, 0, "hopper" + box("0 cobblestone 3")), put(3, 1, -1, "comparator[facing=south]"), put(4, 1, -1, "comparator[facing=south]")],
        [1, 8, 8, 16],
        [at(0, 1), at(1, 1), at(0), at(3, 1), at(4, 1), at(3, 1, -1, "OutputSignal"), at(4, 1, -1, "OutputSignal")],
    ),
    "hopper_locked": (
        [put(0, 1, 0, "hopper" + box("0 dirt 4")), put(0, 0, 0, "barrel"), put(1, 1, 0, "redstone_block")],
        [10, (1, [put(1, 1, 0, "air")]), 10, (10, [put(1, 1, 0, "redstone_block")])],
        [at(0, 1, 0, ""), at(0)],
    ),
    "hopper_brewing": (
        [put(0, 0, 0, "brewing_stand"), put(0, 1, 0, "hopper" + box("0 dirt 1", "1 nether_wart 2")),
         put(1, 0, 0, "hopper[facing=west]" + box("0 potion 2", "1 blaze_powder 2", "2 glass_bottle 1")), put(0, -1, 0, "hopper")],
        [2, 10, 30, 400, 60],
        [at(0, 0, 0, ""), at(0, 1), at(1), at(0, -1)],
    ),
    "hopper_composter": (
        [put(0, 0, 0, "composter"), put(0, 1, 0, "hopper" + box("1 dirt 1", "2 pumpkin_pie 11")), put(0, -1, 0, "hopper")],
        [1, 8, 40, 30, 30],
        [at(0, 1), at(0, -1)],
    ),
    "hopper_jukebox": (
        [put(0, 0, 0, "jukebox"), put(0, 1, 0, "hopper" + box("0 dirt 1", "1 music_disc_11 1", "2 music_disc_13 1")), put(1, 0, 0, "redstone_wire"),
         put(-1, 0, 0, "comparator[facing=east]")],
        [2, 10, (12, [put(0, -1, 0, "hopper")]), 20],
        [at(0, 0, 0, ""), at(0, 1), at(0, -1), at(-1, 0, 0, "OutputSignal")],
    ),
    "hopper_bookshelf": (
        [put(0, 0, 0, "chiseled_bookshelf"), put(0, 1, 0, "hopper" + box("0 stick 1", "1 book 3", "2 written_book 1")), put(-1, 0, 0, "comparator[facing=east]")],
        [2, 8, 8, (10, [put(0, -1, 0, "hopper")]), 40],
        [at(0, 0, 0, ""), at(0, 1), at(0, -1), at(-1, 0, 0, "OutputSignal")],
    ),
    "hopper_pot_and_shulker": (
        [put(0, 0, 0, "decorated_pot"), put(0, 1, 0, "hopper" + box("0 dirt 2", "1 stone 1")), put(3, 0, 0, "shulker_box"),
         put(3, 1, 0, "hopper" + box("0 red_shulker_box 1", "1 stone 2")), put(1, 0, 0, "comparator[facing=west]")],
        [10, 30, (20, [put(0, -1, 0, "hopper"), put(3, -1, 0, "hopper")])],
        [at(0, 0, 0, ""), at(0, 1), at(3), at(3, 1), at(0, -1), at(3, -1)],
    ),
    "hopper_crafter": (
        [put(0, 0, 0, "crafter[orientation=down_south]{disabled_slots:[I;0,4]}"), put(0, 1, 0, "hopper" + box("0 oak_planks 9")), put(1, 0, 0, "comparator[facing=west]")],
        [2, 30, 40],
        [at(0, 0, 0, ""), at(0, 1), at(1, 0, 0, "OutputSignal")],
    ),
    "hopper_items_on_top": (
        [put(0, 0, 0, "hopper"), 'summon item ~0.5 ~1.2 ~0.5 {Item:{id:"dirt",count:20}}', 'summon item ~0.3 ~1.2 ~0.5 {Item:{id:"stone",count:60}}',
         put(2, 0, 0, "hopper"), put(2, 1, 0, "stone"), 'summon item ~2.5 ~2.2 ~0.5 {Item:{id:"dirt",count:1}}'],
        [1, 1, 10, 20],
        [at(0, 0, 0, ""), at(2, 0, 0, "Items")],
    ),
    "hopper_minecarts": (
        [put(0, 0, 0, "rail"), "summon chest_minecart ~0.5 ~ ~0.5 {Items:[{Slot:0b,id:\"dirt\",count:3}]}", put(0, -1, 0, "hopper"),
         put(3, 0, 0, "rail"), "summon hopper_minecart ~3.5 ~ ~0.5", put(3, 1, 0, "barrel" + box("0 stone 3")),
         put(6, 0, 0, "rail"), "summon chest_minecart ~6.5 ~ ~0.5", put(6, 1, 0, "hopper" + box("0 stone 2"))],
        [2, 8, 30],
        [at(0, -1), at(3, 1), at(6, 1), "execute as @e[type=hopper_minecart] run data get entity @s Items", "execute as @e[type=chest_minecart] run data get entity @s Items"],
    ),
    # Crafters and droppers -----------------------------------------------------------------------
    "crafter_pulse": (
        [put(0, 0, 0, "crafter[orientation=east_up]" + box("0 oak_planks 2", "1 oak_planks 1", "3 oak_planks 1", "4 oak_planks 1")), put(1, 0, 0, "barrel")],
        [(3, [put(0, 1, 0, "redstone_block")]), 1, 1, 4, 1, 3, (6, [put(0, 1, 0, "air")]), (6, [put(0, 1, 0, "redstone_block")])],
        [at(0, 0, 0, ""), at(1)],
    ),
    "crafter_throws": (
        [put(0, 0, 0, "crafter[orientation=up_north]" + box("0 milk_bucket 1", "1 milk_bucket 1", "2 milk_bucket 1", "3 sugar 1", "4 egg 1", "5 sugar 1",
                                                            "6 wheat 1", "7 wheat 1", "8 wheat 1"))],
        [(6, [put(1, 0, 0, "redstone_block")])],
        [at(0, 0, 0, ""), ITEMS],
    ),
    "crafter_into_crafter": (
        [put(0, 0, 0, "crafter[orientation=east_up]" + box("0 oak_log 1")), put(1, 0, 0, "crafter[orientation=east_up]{disabled_slots:[I;1]}")],
        [(6, [put(0, 1, 0, "redstone_block")])],
        [at(0, 0, 0, ""), at(1, 0, 0, "")],
    ),
    "dropper": (
        [put(0, 0, 0, "dropper[facing=east]" + box("4 arrow 3")), put(1, 0, 0, "chest"), put(0, 0, 3, "dropper[facing=up]" + box("2 water_bucket 1")),
         put(0, 0, 6, "dropper[facing=east]" + box("4 red_shulker_box 1")), put(1, 0, 6, "shulker_box"), put(4, 0, 0, "dropper")],
        [(5, [put(0, 1, 0, "redstone_block"), put(1, 0, 3, "redstone_block"), put(0, 1, 6, "redstone_block"), put(4, 1, 0, "redstone_block")]),
         (5, [put(0, 1, 0, "air")]), (5, [put(0, 1, 0, "redstone_block")])],
        [at(0), at(1), at(0, 0, 3), at(0, 0, 6), at(1, 0, 6), ITEMS],
    ),
    # Furnaces ------------------------------------------------------------------------------------
    "furnace_smelting": (
        [put(0, 0, 0, "furnace" + box("0 raw_iron 3", "1 coal 1"))],
        [1, 1, 198, 1, 200, 200, 2],
        [at(0, 0, 0, "")],
    ),
    "furnace_kinds": (
        [put(0, 0, 0, "blast_furnace" + box("0 raw_gold 1", "1 lava_bucket 1")), put(2, 0, 0, "smoker" + box("0 beef 2", "1 stick 3")),
         put(4, 0, 0, "smoker" + box("0 raw_iron 1", "1 coal 1")), put(6, 0, 0, "furnace" + box("0 wet_sponge 1", "1 stick 2", "2 sponge 1"))],
        [1, 48, 2, 60, 100],
        [at(0, 0, 0, ""), at(2, 0, 0, ""), at(4, 0, 0, ""), at(6, 0, 0, "")],
    ),
    "furnace_goes_out": (
        [put(0, 0, 0, "furnace" + box("0 beef 1", "1 stick 1")), put(2, 0, 0, "furnace" + box("0 beef 1", "1 coal 1", "2 porkchop 1"))],
        [99, 1, 1, 10, 45, (5, ["data merge block ~ ~ ~ " + box("0 beef 1", "1 stick 1")]), (3, ["data modify block ~ ~ ~ Items[0].id set value \"minecraft:porkchop\""])],
        [at(0, 0, 0, ""), at(2, 0, 0, "")],
    ),
    # Brewing -------------------------------------------------------------------------------------
    "brewing": (
        [put(0, 0, 0, "brewing_stand" + box("0 potion 1", "2 potion 1", "3 nether_wart 2", "4 blaze_powder 2")),
         'data merge block ~ ~ ~ {Items:[{Slot:0b,id:"potion",count:1,components:{potion_contents:{potion:"water"}}},{Slot:1b,id:"potion",count:1,'
         'components:{potion_contents:{potion:"awkward"}}},{Slot:3b,id:"nether_wart",count:2},{Slot:4b,id:"blaze_powder",count:2}]}'],
        [1, 1, 398, 1, 3],
        [at(0, 0, 0, "")],
    ),
    "brewing_containers": (
        [put(0, 0, 0, "brewing_stand"),
         'data merge block ~ ~ ~ {Fuel:3b,Items:[{Slot:0b,id:"potion",count:1,components:{potion_contents:{potion:"healing"}}},{Slot:1b,id:"splash_potion",count:1,'
         'components:{potion_contents:{potion:"swiftness"}}},{Slot:3b,id:"gunpowder",count:1}]}',
         put(2, 0, 0, "brewing_stand"),
         'data merge block ~2 ~ ~ {Fuel:1b,Items:[{Slot:0b,id:"splash_potion",count:1,components:{potion_contents:{potion:"strong_healing"}}},'
         '{Slot:3b,id:"dragon_breath",count:1}]}',
         put(4, 0, 0, "brewing_stand"),
         'data merge block ~4 ~ ~ {Fuel:1b,Items:[{Slot:0b,id:"potion",count:1,components:{potion_contents:{potion:"night_vision"}}},'
         '{Slot:1b,id:"potion",count:1,components:{potion_contents:{potion:"swiftness"}}},{Slot:3b,id:"fermented_spider_eye",count:1}]}'],
        [2, 398, 3, (3, ["data remove block ~4 ~ ~ Items[0]"])],
        [at(0, 0, 0, ""), at(2, 0, 0, ""), at(4, 0, 0, "")],
    ),
    # Beacons, conduits ---------------------------------------------------------------------------
    "beacon": (
        ["fill ~-2 ~ ~-2 ~2 ~ ~2 iron_block", "fill ~-1 ~1 ~-1 ~1 ~1 ~1 gold_block", put(0, 2, 0, 'beacon{primary_effect:"minecraft:speed"}'),
         "effect clear @a"],
        [79, 1, 80, 80, (30, [put(0, 5, 0, "stone")]), 80, (20, [put(0, 5, 0, "red_stained_glass")]), 80],
        [at(0, 2, 0, ""), "execute as @a run data get entity @s active_effects[0].id"],
    ),
    # Spawners ------------------------------------------------------------------------------------
    "spawner": (
        [put(0, 0, 0, 'spawner{Delay:3,MinSpawnDelay:20,MaxSpawnDelay:20,SpawnCount:1,MaxNearbyEntities:3,SpawnRange:1,'
                      'SpawnData:{entity:{id:"minecraft:pig",NoAI:1b,Silent:1b,Pos:[162.5d,120d,2.5d]},custom_spawn_rules:{sky_light_limit:{min_inclusive:0,max_inclusive:15}}}}')],
        [1, 3, 1, 20, 21, 21, 21],
        [at(0, 0, 0, "Delay"), "execute as @e[type=pig] run data get entity @s Pos"],
    ),
    "spawner_needs_player": (
        [put(0, 0, 0, 'spawner{Delay:3,RequiredPlayerRange:3,SpawnCount:1,MinSpawnDelay:9,MaxSpawnDelay:9,SpawnData:{entity:{id:"minecraft:cow",NoAI:1b}}}')],
        [10],
        [at(0, 0, 0, ""), MOBS],
    ),
    # Built mobs ----------------------------------------------------------------------------------
    "golems": (
        [put(0, 0, 0, "iron_block"), put(0, 1, 0, "iron_block"), put(-1, 1, 0, "iron_block"), put(1, 1, 0, "iron_block"),
         put(4, 0, 0, "snow_block"), put(4, 1, 0, "snow_block"), put(-4, 0, 0, "iron_block"), put(-4, 1, 0, "iron_block"), put(-4, 1, 1, "iron_block"),
         put(-4, 1, -1, "iron_block"), put(-4, 0, 1, "stone")],
        [(1, [put(0, 2, 0, "carved_pumpkin"), put(4, 2, 0, "jack_o_lantern"), put(-4, 2, 0, "carved_pumpkin")])],
        [MOBS, "execute as @e[type=iron_golem] run data get entity @s PlayerCreated"],
    ),
}

# item in the dispenser -> blocks in front (at ~1 ~ ~, plus what else is needed) and what to look at
DISPENSED: dict[str, tuple[str, list[str]]] = {
    "arrow": ("arrow 2", []),
    "tipped_arrow": ("tipped_arrow 1", []),
    "spectral_arrow": ("spectral_arrow 1", []),
    "egg": ("egg 1", []),
    "snowball": ("snowball 2", []),
    "experience_bottle": ("experience_bottle 1", []),
    "splash_potion": ("splash_potion 1", []),
    "fire_charge": ("fire_charge 1", []),
    "wind_charge": ("wind_charge 1", []),
    "firework": ("firework_rocket 1", []),
    "boat_on_land": ("oak_boat 1", []),
    "boat_in_water": ("oak_boat 1", [put(1, 0, 0, "water")]),
    "raft_above_water": ("bamboo_raft 1", [put(1, -1, 0, "water")]),
    "minecart_on_rail": ("minecart 1", [put(1, 0, 0, "rail")]),
    "minecart_no_rail": ("chest_minecart 1", []),
    "armor_stand": ("armor_stand 1", []),
    "spawn_egg": ("cow_spawn_egg 2", []),
    "water_bucket": ("water_bucket 1", []),
    "water_bucket_blocked": ("water_bucket 1", [put(1, 0, 0, "stone")]),
    "water_bucket_waterlogs": ("water_bucket 1", [put(1, 0, 0, "oak_stairs")]),
    "lava_bucket": ("lava_bucket 1", []),
    "powder_snow_bucket": ("powder_snow_bucket 1", []),
    "cod_bucket": ("cod_bucket 1", []),
    "bucket_water": ("bucket 1", [put(1, 0, 0, "water")]),
    "bucket_stack": ("bucket 3", [put(1, 0, 0, "lava")]),
    "bucket_nothing": ("bucket 1", []),
    "bucket_waterlogged": ("bucket 1", [put(1, 0, 0, "oak_stairs[waterlogged=true]")]),
    "flint_air": ("flint_and_steel 1", []),
    "flint_campfire": ("flint_and_steel 1", [put(1, 0, 0, "campfire[lit=false]")]),
    "flint_tnt": ("flint_and_steel 1", [put(1, 0, 0, "tnt")]),
    "flint_nothing": ("flint_and_steel 1", [put(1, 0, 0, "stone")]),
    "bone_meal_nothing": ("bone_meal 2", []),
    "bone_meal_bush": ("bone_meal 2", [put(1, -1, 0, "dirt"), put(1, 0, 0, "sweet_berry_bush[age=1]")]),
    "tnt": ("tnt 2", []),
    "shulker_box": ("red_shulker_box 1", []),
    "shulker_box_above_air": ("shulker_box 1", [put(1, -1, 0, "air")]),
    "shulker_box_blocked": ("shulker_box 1", [put(1, 0, 0, "stone")]),
    "glass_bottle_water": ("glass_bottle 2", [put(1, 0, 0, "water")]),
    "glass_bottle_honey": ("glass_bottle 1", [put(1, 0, 0, "bee_nest[honey_level=5]")]),
    "glass_bottle_nothing": ("glass_bottle 1", []),
    "glowstone_anchor": ("glowstone 2", [put(1, 0, 0, "respawn_anchor")]),
    "glowstone_full_anchor": ("glowstone 2", [put(1, 0, 0, "respawn_anchor[charges=4]")]),
    "glowstone_nothing": ("glowstone 2", []),
    "shears_hive": ("shears 1", [put(1, 0, 0, "beehive[honey_level=5]")]),
    "shears_nothing": ("shears 1", []),
    "honeycomb_copper": ("honeycomb 1", [put(1, 0, 0, "exposed_copper")]),
    "honeycomb_nothing": ("honeycomb 1", []),
    "water_bottle_mud": ("potion[potion_contents={potion:\"water\"}] 1", [put(1, 0, 0, "dirt")]),
    "water_bottle_nothing": ("potion[potion_contents={potion:\"water\"}] 1", []),
    "helmet_nobody": ("diamond_helmet 1", []),
    "helmet_stand": ("diamond_helmet 1", ["summon armor_stand ~1.5 ~ ~0.5"]),
    "carved_pumpkin_nothing": ("carved_pumpkin 1", []),
    "carved_pumpkin_golem": ("carved_pumpkin 1", [put(1, -1, 0, "snow_block"), put(1, -2, 0, "snow_block")]),
    "stick": ("stick 3", []),
}


def _dispense(item: str, extra: list[str]) -> Case:
    name, count = item.rsplit(" ", 1)
    fill = f"item replace block ~ ~ ~ container.4 with {name} {count}"
    return (
        [put(0, 0, 0, "dispenser[facing=east]"), *extra, fill],
        [(3, [put(0, 1, 0, "redstone_block")]), 1, 1],
        [at(0, 0, 0, "Items"), ITEMS, "execute as @e[type=!item,type=!player,distance=..40] run data get entity @s OnGround"],
    )


def get_scenarios() -> list[Scenario]:
    out = [_make(k, v) for k, v in CASES.items()]
    out += [_make(f"dispenser_{k}", _dispense(*v)) for k, v in DISPENSED.items()]
    return out
