"""Rain, snow, frost and lightning."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext

BOX = "fill 156 120 -4 168 124 8"


def _blocks(ctx: ScenarioContext, places: dict[str, tuple[int, int, int]]) -> None:
    for name, (x, y, z) in places.items():
        ctx.record_check(name, ctx.get_block(x - 160, y - 120, z))


def _ticks(ctx: ScenarioContext, n: int) -> None:
    """Let the world go on for so many ticks, however long a busy server takes for them."""

    def now() -> int:
        return int(re.findall(r"\d+", str(ctx.ask("time query gametime")))[-1])

    end = now() + n
    for _ in range(200):
        ctx.bot.drain(0.5)
        if now() >= end:
            return


def _precipitation(biome: str, checks: dict[str, tuple[int, int, int]], raining: bool = True):
    def run(ctx: ScenarioContext) -> None:
        for line in [
            f"fillbiome 148 112 -12 175 127 15 {biome}",
            "fill 162 119 2 166 119 6 water",
            "setblock 158 120 4 cauldron",
            "setblock 158 120 6 water_cauldron[level=2]",
            "setblock 158 120 2 powder_snow_cauldron[level=1]",
            "setblock 156 123 0 stone",
            "setblock 164 120 -2 oak_slab[type=bottom]",
            "setblock 162 120 -2 oak_slab[type=top]",
            "setblock 160 120 -2 torch",
            "setblock 166 120 -3 snow[layers=3]",
            "setblock 158 120 -2 oak_leaves[persistent=true]",
            "setblock 167 120 7 glowstone",
            "setblock 161 120 6 dirt_path",
            "setblock 161 120 7 farmland",
        ] + (["weather rain 6000"] if raining else ["weather clear 6000"]):
            ctx.ask(line)
        _ticks(ctx, 50)
        ctx.ask("gamerule randomTickSpeed 20000")
        _ticks(ctx, 160)
        ctx.ask("gamerule randomTickSpeed 0")
        ctx.bot.drain(0.2)
        _blocks(ctx, checks)
        for line in ("weather clear", "gamerule randomTickSpeed 3", "fillbiome 148 112 -12 175 127 15 plains"):
            ctx.ask(line)

    return run


PLACES = {
    "floor": (160, 120, 3),
    "water_edge": (162, 119, 4),
    "water_corner": (166, 119, 6),
    "water_middle": (164, 119, 4),
    "cauldron": (158, 120, 4),
    "water_cauldron": (158, 120, 6),
    "snow_cauldron": (158, 120, 2),
    "under_a_roof": (156, 120, 0),
    "on_the_roof": (156, 124, 0),
    "on_a_bottom_slab": (164, 121, -2),
    "on_a_top_slab": (162, 121, -2),
    "next_to_a_torch": (161, 120, -2),
    "far_from_the_torch": (167, 120, -4),
    "on_leaves": (158, 121, -2),
    "deeper_snow": (166, 120, -3),
    "next_to_glowstone": (166, 120, 7),
    "on_a_path": (161, 121, 6),
    "on_farmland": (161, 121, 7),
}


def _lightning(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamerule doFireTick false")
    kinds = ["creeper", "pig", "villager", "mooshroom", "turtle", "iron_golem", "armor_stand", "ravager", "witch", "strider"]
    for i, kind in enumerate(kinds):
        ask(f"summon {kind} 164 120 0 {{NoAI:1b,Tags:[t],PersistenceRequired:1b}}")
        ask("summon lightning_bolt 164 120 0")
        ctx.bot.drain(1.2)
        # How often it is hurt depends on how long the bolt flickers.
        there = ask("execute as @e[type=!player,distance=..20] run data get entity @s Health")
        ctx.record_check(f"{kind}_becomes", [re.sub(r"[\d.]+f", "<health>", x) for x in there])
        if kind == "creeper":
            ctx.record_check("creeper_powered", ask("data get entity @e[type=creeper,limit=1] powered"))
        if kind == "mooshroom":
            ctx.record_check("mooshroom_type", ask("data get entity @e[type=mooshroom,limit=1] Type"))
        if kind == "pig":
            ctx.record_check("pig_gear", ask("data get entity @e[type=zombified_piglin,limit=1] equipment"))
        for _ in range(2):
            ask("kill @e[type=!player]")
            ctx.bot.drain(0.1)


def _rods(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamerule doFireTick false")
    ask("setblock 164 120 0 waxed_oxidized_copper")
    ask("setblock 164 121 0 lightning_rod[facing=up]")
    ask("setblock 166 120 4 oxidized_copper")
    ask("setblock 166 121 4 lightning_rod[facing=up]")
    ask("setblock 158 120 4 weathered_cut_copper")
    ask("setblock 165 120 0 redstone_wire")
    ask("summon lightning_bolt 164.5 122 0.5")
    ask("summon lightning_bolt 166.5 122 4.5")
    ask("summon lightning_bolt 158.5 121 4.5")
    ctx.bot.drain(1.5)
    _blocks(ctx, {"waxed": (164, 120, 0), "rod": (164, 121, 0), "oxidized": (166, 120, 4), "without_rod": (158, 120, 4)})


def _things(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    ask("gamerule doFireTick false")
    ask('summon item 164 120 0 {Item:{id:"stone",count:1},Tags:[a]}')
    ask('summon item 164 120 1 {Item:{id:"netherite_ingot",count:1},Tags:[b]}')
    ask("summon experience_orb 163 120 0 {Value:5,Tags:[c]}")
    ask("summon oak_boat 165 120 1 {Tags:[d]}")
    ask("summon item_frame 164 121 0 {Tags:[e],Facing:1b}")
    ask("summon lightning_bolt 164 120 0")
    ctx.bot.drain(1.2)
    for t in "abd":
        ctx.record_check(f"thing_{t}", ask(f"execute if entity @e[tag={t}]"))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"weather_{name}", category="weather", description=f"Weather: {name}", run_fn=run, use_tick_freeze=False, difficulty="easy", **kw)

    return [
        make("rain_on_plains", _precipitation("plains", PLACES)),
        make("snow_on_snowy_plains", _precipitation("snowy_plains", PLACES)),
        make("frost_without_rain", _precipitation("snowy_plains", PLACES, raining=False)),
        make("rain_on_desert", _precipitation("desert", PLACES)),
        make("lightning_on_mobs", _lightning),
        make("lightning_on_rods", _rods),
        make("lightning_on_things", _things),
    ]
