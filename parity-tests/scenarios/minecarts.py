"""Minecarts among others: who pushes and stops them, what they do to their riders, how their load slows them down,
and what blocks, falls and arrows do to them. Each case builds something with commands (`~` is the arena), steps, and
reads where everybody is and how fast."""

from __future__ import annotations

import re
from typing import Any

from harness.dsl import Scenario, ScenarioContext

TRACK = "fill ~ ~ ~ ~12 ~ ~ rail[shape=east_west]"
STILL = "attribute @e[tag=m,limit=1] movement_speed base set 0"
STACKS = "Items:[" + ",".join(f'{{Slot:{i}b,id:"stone",count:64}}' for i in range(6)) + "]"
EAST = "Motion:[0.4d,0d,0d]"


def cart(tag: str, kind: str, x: float, y: float = 0.0625, z: float = 0.5, nbt: str = "") -> str:
    return f"summon {kind} ~{x} ~{y} ~{z} {{Tags:[{tag}]{',' + nbt if nbt else ''}}}"


def powered(x: int) -> list[str]:
    return [f"setblock ~{x} ~-1 ~ redstone_block", f"setblock ~{x} ~ ~ activator_rail[shape=east_west,powered=true]"]


# name -> commands before, ticks between the looks, who to look at, further questions
CASES: dict[str, tuple[list[str], list[int], str, list[str]]] = {
    "cart_hits_cart": ([TRACK, cart("p", "minecart", 0.5, nbt=EAST), cart("q", "minecart", 3.5)], [4] * 6, "pq", []),
    "furnace_cart_pushes_train": (
        [TRACK, cart("p", "furnace_minecart", 0.5, nbt="Fuel:200s,PushX:1d,PushZ:0d"), cart("q", "minecart", 2.0), cart("r", "chest_minecart", 3.2)],
        [5] * 5, "pqr", [],
    ),
    "cow_pushes_older_cart": ([TRACK, cart("q", "chest_minecart", 3.5), cart("m", "cow", 3.0, 0, nbt="NoAI:1b")], [3] * 4, "qm", []),
    "cow_pushes_younger_cart": ([TRACK, cart("m", "cow", 3.0, 0, nbt="NoAI:1b"), cart("q", "chest_minecart", 3.5)], [3] * 4, "qm", []),
    "golem_stops_cart": ([TRACK, cart("q", "chest_minecart", 0.5, nbt=EAST), cart("m", "iron_golem", 5.0, 0), STILL], [4] * 5, "qm", []),
    "cart_takes_cow": ([TRACK, cart("q", "minecart", 0.5, nbt=EAST), cart("m", "cow", 4.0, 0), STILL], [4] * 5, "qm", []),
    "load_slows_down": (
        [x for i in range(4) for x in [f"fill ~ ~ ~{i} ~12 ~ ~{i} rail[shape=east_west]"]]
        + [cart("p", "chest_minecart", 0.5, nbt=EAST), cart("q", "chest_minecart", 0.5, z=1.5, nbt=STACKS + "," + EAST),
           cart("r", "hopper_minecart", 0.5, z=2.5, nbt=EAST), cart("s", "tnt_minecart", 0.5, z=3.5, nbt=EAST)],
        [5] * 4, "pqrs", [],
    ),
    "activator_throws_out": ([*powered(3), cart("q", "minecart", 3.5, nbt="Passengers:[{id:cow,Tags:[m],NoAI:1b}]")], [1, 2], "qm", []),
    "activator_stops_hopper": (
        [*powered(0), "setblock ~3 ~ ~ activator_rail[shape=east_west]", cart("q", "hopper_minecart", 0.5), cart("r", "hopper_minecart", 3.5, nbt="Enabled:0b")],
        [3], "", ["data get entity @e[tag=q,limit=1] Enabled", "data get entity @e[tag=r,limit=1] Enabled"],
    ),
    "sticky_blocks": (
        ["setblock ~ ~ ~ cobweb", "setblock ~4 ~ ~ powder_snow", "setblock ~8 ~-1 ~ honey_block", "setblock ~11 ~-1 ~ soul_sand"]
        + [cart(t, "minecart", x, 1.5, nbt="Motion:[0.05d,0d,0d]") for t, x in (("p", 0.5), ("q", 4.5), ("r", 8.5), ("s", 11.5))],
        [3] * 4, "pqrs", [],
    ),
    "lava": (["setblock ~3 ~-1 ~ lava", cart("q", "chest_minecart", 3.5, -0.5)], [1, 2, 10], "", ["execute if entity @e[tag=q]"]),
    "burns": (
        ["setblock ~3 ~-1 ~ netherrack", "setblock ~3 ~ ~ fire", "setblock ~7 ~-1 ~ magma_block", "setblock ~10 ~ ~ campfire",
         cart("p", "minecart", 3.5, 0), cart("q", "minecart", 7.5, 0), cart("r", "minecart", 10.5, 0.5)],
        [10] * 5, "", [f"execute if entity @e[tag={t}]" for t in "pqr"],
    ),
    "tnt_cart_falls": (
        [cart("p", "tnt_minecart", 2.5, 2.5), cart("q", "tnt_minecart", 9.5, 4.0)], [30], "", [f"execute if entity @e[tag={t}]" for t in "pq"],
    ),
    "tnt_cart_spares_rails": (
        [TRACK, *powered(3), cart("q", "tnt_minecart", 3.5)], [90], "",
        ["execute if entity @e[tag=q]", *(f"execute if block ~{x} ~ ~ #rails" for x in range(9)), *(f"execute if block ~{x} ~-1 ~ air" for x in range(9))],
    ),
    "burning_arrow_on_tnt_cart": (
        [TRACK, cart("q", "tnt_minecart", 3.5), "summon arrow ~3.5 ~3 ~0.5 {Fire:200s,Motion:[0d,-2d,0d]}"], [3], "", ["execute if entity @e[tag=q]"],
    ),
    "spawner_cart": (
        [cart("q", "spawner_minecart", 3.5, 0, nbt='Delay:3s,MinSpawnDelay:200s,MaxSpawnDelay:200s,SpawnCount:1s,SpawnRange:1s,MaxNearbyEntities:9s,'
              'RequiredPlayerRange:32s,SpawnData:{entity:{id:"minecraft:pig",NoAI:1b,Silent:1b,Pos:[162.5d,120d,2.5d]},'
              'custom_spawn_rules:{sky_light_limit:{min_inclusive:0,max_inclusive:15}}}')],
        [2, 4, 5], "", ["data get entity @e[tag=q,limit=1] Delay", "execute if entity @e[type=pig]"],
    ),
}

# block a cart with a cow lands on -> height of the fall
LANDINGS = {"stone": 10, "hay_block": 10, "slime_block": 10, "red_bed": 10, "pointed_dripstone[vertical_direction=up,thickness=tip]": 6}

LOADS = {
    "empty": ("chest_minecart", ""),
    "four_stacks": ("chest_minecart", STACKS.replace(',{Slot:4b,id:"stone",count:64},{Slot:5b,id:"stone",count:64}', "")),
    "plain": ("minecart", ""),
    "command": ("command_block_minecart", "SuccessCount:5"),
}


def _numbers(ctx: ScenarioContext, tag: str, path: str) -> Any:
    found = re.findall(r"-?\d+\.\d+(?:E-?\d+)?(?=d)", ctx.query_data_get(f"@e[tag={tag},limit=1]", path))
    v = [float(x) for x in found]
    if path == "Pos" and len(v) == 3:
        v = [v[0] - ctx.ox, v[1] - ctx.oy, v[2] - ctx.oz]
    return [round(x, 3) + 0.0 for x in v]


def _look(ctx: ScenarioContext, tags: str) -> dict[str, Any]:
    return {t: [_numbers(ctx, t, "Pos"), _numbers(ctx, t, "Motion")] for t in tags}


def _here(ctx: ScenarioContext, line: str) -> list[str]:
    return [x for x in ctx.ask(f"execute positioned {ctx.ox}.0 {ctx.oy} {ctx.oz}.0 run {line}") if "commands.tick" not in x and "commands.time" not in x]


def _start(ctx: ScenarioContext) -> None:
    ctx.ask(f"tp OracleA {ctx.ox + 6.5} {ctx.oy + 8} {ctx.oz + 10.5}")
    ctx.fill(-2, -1, -4, 14, -1, 8, "stone")
    ctx.ask("kill @e[type=!player]")
    ctx.step_ticks(20)


def _run_case(case: tuple[list[str], list[int], str, list[str]]):
    def run(ctx: ScenarioContext) -> None:
        build, steps, tags, questions = case
        _start(ctx)
        for line in build:
            _here(ctx, line)
        for i, n in enumerate(steps):
            ctx.step_ticks(n)
            if tags:
                ctx.record_check(f"{i}_moves", _look(ctx, tags))
            if questions:
                ctx.record_check(f"{i}_answers", [_here(ctx, q) for q in questions])

    return run


def _player_pushes(ctx: ScenarioContext) -> None:
    _start(ctx)
    _here(ctx, TRACK)
    _here(ctx, cart("q", "minecart", 3.5))
    ctx.ask(f"tp OracleA {ctx.ox + 2.9} {ctx.oy} {ctx.oz + 0.5}")
    ctx.bot.send_move(ctx.ox + 2.9, ctx.oy, ctx.oz + 0.5, 0.0, 0.0, True)
    for i in range(4):
        ctx.step_ticks(3)
        ctx.record_check(f"{i}_moves", _look(ctx, "q"))


def _rider_starts(ctx: ScenarioContext) -> None:
    """A cart with a player goes on while the game is frozen, so only the direction is compared."""
    _start(ctx)
    _here(ctx, TRACK)
    _here(ctx, cart("q", "minecart", 5.5))
    ctx.step_ticks(1)
    ctx.ask("ride OracleA mount @e[tag=q,limit=1]")
    ctx.bot.send_move(ctx.ox + 5.5, ctx.oy, ctx.oz + 0.5, -90.0, 0.0, True)
    ctx.step_ticks(4)
    ctx.record_check("waits", _look(ctx, "q"))
    for name, keys in (("forward", 1), ("back", 2)):
        ctx.bot.send_player_input(keys)
        before = _numbers(ctx, "q", "Motion")
        ctx.step_ticks(6)
        after = _numbers(ctx, "q", "Motion")
        ctx.record_check(name, "east" if after[0] > before[0] else "west" if after[0] < before[0] else "still")
    ctx.bot.send_player_input(0)
    ctx.ask("ride OracleA dismount")


def _riders_fall(ctx: ScenarioContext) -> None:
    for block, high in LANDINGS.items():
        _start(ctx)
        name = block.split("[")[0]
        y = 0 if "dripstone" in name else -1
        _here(ctx, f"setblock ~3 ~{y} ~ {block}")
        _here(ctx, cart("q", "minecart", 3.5, high, nbt="Passengers:[{id:cow,Tags:[m],Health:10f}]"))
        ctx.step_ticks(40)
        ctx.record_check(name, [_here(ctx, "data get entity @e[tag=m,limit=1] Health"), _here(ctx, "data get entity @e[tag=q,limit=1] fall_distance")])
        ctx.setblock(3, y, 0, "air")


def _comparator(ctx: ScenarioContext) -> None:
    _start(ctx)
    ctx.setblock(3, 0, 0, "detector_rail[shape=north_south]")
    ctx.setblock(4, 0, 0, "comparator[facing=west]")
    ctx.setblock(5, 0, 0, "redstone_wire")
    ctx.step_ticks(2)
    for name, (kind, nbt) in LOADS.items():
        _here(ctx, cart("q", kind, 3.5, nbt=nbt))
        ctx.step_ticks(6)
        ctx.record_check(name, [ctx.get_block(3, 0, 0), ctx.get_block(5, 0, 0)])
        ctx.ask("kill @e[tag=q]")
        ctx.step_ticks(24)
    ctx.record_check("gone", [ctx.get_block(3, 0, 0), ctx.get_block(5, 0, 0)])


def get_scenarios() -> list[Scenario]:
    def make(name: str, run) -> Scenario:
        return Scenario(id=f"minecart_{name}", category="minecarts", description=f"Minecarts: {name.replace('_', ' ')}", run_fn=run, use_tick_freeze=True)

    return [make(name, _run_case(case)) for name, case in CASES.items()] + [
        make("player_pushes", _player_pushes),
        make("rider_starts", _rider_starts),
        make("riders_fall", _riders_fall),
        make("comparator", _comparator),
    ]
