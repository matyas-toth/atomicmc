"""Pistons moving what stands in their way or on what they move: mobs, items, carts and players."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext

THING = {
    "cow": "{NoAI:1b,Tags:[t]}",
    "husk": "{NoAI:1b,Tags:[t]}",
    "item": "{Item:{id:stone,count:1},PickupDelay:32767,Motion:[0d,0d,0d],Tags:[t]}",
    "minecart": "{Tags:[t]}",
    "armor_stand": "{Tags:[t]}",
    "tnt": "{fuse:200,Tags:[t],Motion:[0d,0d,0d]}",
    "marker": "{Tags:[t]}",
    "falling_block": '{BlockState:{Name:"minecraft:sand"},Time:1,NoGravity:1b,Tags:[t]}',
    "slime": "{NoAI:1b,Size:0,Tags:[t]}",
}


def _pos(ctx: ScenarioContext, what: str = "Pos") -> list[float]:
    line = " ".join(ctx.ask(f"data get entity @e[tag=t,limit=1] {what}"))
    off = (ctx.ox, ctx.oy, ctx.oz) if what == "Pos" else (0, 0, 0)
    return [round(float(v) - o, 3) for v, o in zip(re.findall(r"(-?\d[\d.E-]*)d", line), off)]


def _go(ctx: ScenarioContext, check: str, kind: str, at: tuple[float, float, float], power: tuple[int, int, int], back: bool = False, more: str = "") -> None:
    ctx.summon(kind, *at, "{" + more + THING[kind][1:])
    ctx.step_ticks(2)
    path = [_pos(ctx)]
    ctx.setblock(*power, "redstone_block")
    for _ in range(5):
        ctx.step_ticks(1)
        path.append(_pos(ctx))
    ctx.record_check(check, path)
    if kind != "item" or more:
        # Items at rest move once in four ticks, which tick depends on their id.
        ctx.record_check(f"{check}_motion", _pos(ctx, "Motion"))
    if back:
        ctx.setblock(*power, "air")
        path = []
        for _ in range(5):
            ctx.step_ticks(1)
            path.append(_pos(ctx))
        ctx.record_check(f"{check}_back", path)
    ctx.setblock(*power, "air")
    ctx.step_ticks(4)
    ctx.ask("kill @e[tag=t]")
    ctx.step_ticks(1)


def _pushed(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 0, 3, "piston[facing=east]")
    for kind in THING:
        _go(ctx, kind, kind, (1.4, 0, 3.0), (-1, 0, 3))


def _lifted(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 0, 3, "piston[facing=up]")
    for kind in ("cow", "tnt", "minecart", "armor_stand"):
        ctx.setblock(0, 2, 3, "air")
        ctx.setblock(0, 1, 3, "stone")
        _go(ctx, kind, kind, (0.0, 2, 3.0), (-1, 0, 3), back=True)
    ctx.setblock(0, 2, 3, "air")
    ctx.setblock(0, 1, 3, "oak_slab[type=bottom]")
    _go(ctx, "slab", "cow", (0.0, 1.5, 3.0), (-1, 0, 3))


def _by_a_block(ctx: ScenarioContext) -> None:
    # In the air, where slime and honey have nothing else to take along.
    ctx.setblock(0, 2, 3, "sticky_piston[facing=east]")
    for block in ("stone", "slime_block", "honey_block", "oak_stairs[facing=west]", "oak_slab[type=bottom]"):
        ctx.setblock(1, 2, 3, block)
        for kind in ("cow", "item", "tnt"):
            _go(ctx, f"{block.split('[')[0]}_{kind}", kind, (2.4, 2, 3.0), (-1, 2, 3), back=True, more="NoGravity:1b,")
        ctx.setblock(1, 2, 3, "air")
        ctx.setblock(2, 2, 3, "air")


def _on_a_block(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 2, 3, "sticky_piston[facing=east]")
    for block in ("stone", "slime_block", "honey_block"):
        ctx.setblock(1, 2, 3, block)
        for kind in ("cow", "tnt", "minecart"):
            _go(ctx, f"{block}_{kind}", kind, (1.0, 3 if (block, kind) != ("honey_block", "cow") else 2.9375, 3.0), (-1, 2, 3), back=True)
        ctx.setblock(1, 2, 3, "air")
        ctx.setblock(2, 2, 3, "air")


def _against_a_wall(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 0, 3, "piston[facing=east]")
    ctx.setblock(3, 0, 3, "stone")
    ctx.setblock(3, 1, 3, "stone")
    for kind in ("cow", "item", "minecart"):
        _go(ctx, kind, kind, (1.9, 0, 3.0), (-1, 0, 3))


def _down(ctx: ScenarioContext) -> None:
    ctx.setblock(0, 3, 3, "piston[facing=down]")
    for kind in ("cow", "item"):
        _go(ctx, kind, kind, (0.0, 1.2, 3.0), (-1, 3, 3))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"piston_{name}", category="pistons", description=f"Pistons: {name.replace('_', ' ')}", run_fn=run, gamerules={"doMobLoot": "false", "doEntityDrops": "false"}, **kw)

    return [
        make("pushed", _pushed, meta={"kinds": sorted(THING)}),
        make("lifted", _lifted),
        make("by_a_block", _by_a_block),
        make("on_a_block", _on_a_block),
        make("against_a_wall", _against_a_wall),
        make("down", _down),
    ]
