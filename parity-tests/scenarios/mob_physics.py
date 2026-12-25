"""Mob physics tick by tick: falling, sliding, fluids, sticky and bouncy blocks, effects.

The mobs keep their AI but cannot walk (movement speed 0), so the path is fully determined."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext

STILL = 'attributes:[{id:"minecraft:movement_speed",base:0.0}]'
TANK = [(-2, 0, -2, 2, 4, 2, "glass"), (-1, 0, -1, 1, 4, 1, "water")]
CURRENT = [(-5, 0, -1, 5, 0, -1, "glass"), (-5, 0, 1, 5, 0, 1, "glass"), (-4, 0, 0, -4, 0, 0, "water")]
BUBBLES = [(-2, 0, -2, 2, 6, 2, "glass"), (-1, 0, -1, 1, 0, 1, "soul_sand"), (-1, 1, -1, 1, 5, 1, "water")]
LAVA = [(-2, 0, -2, 2, 2, 2, "glass"), (-1, 0, -1, 1, 1, 1, "lava")]
MIDDLE = (0.5, 0, 0.5)

# id, mob, position, extra NBT, steps, ticks per step, blocks to place first
CASES = [
    ("fall", "cow", (0.5, 6, 0.5), "", 16, 1, []),
    ("throw", "cow", MIDDLE, "Motion:[0.5,0.42,0.0]", 20, 1, []),
    ("slide_on_ice", "zombie", (-3.5, 0, 0.5), "Motion:[0.5,0.0,0.0]", 12, 1, [(-6, -1, -6, 6, -1, 6, "ice")]),
    ("sink_in_water", "zombie", (0.5, 5, 0.5), "", 14, 2, TANK),
    ("drift_in_water", "zombie", (0.5, 3, 0.5), "Motion:[0.3,0.0,0.1]", 12, 1, TANK),
    ("cobweb", "cow", (0.5, 3, 0.5), "", 12, 1, [(0, 0, 0, 0, 3, 0, "cobweb")]),
    ("honey_block", "cow", (0.5, 3, 0.5), "Motion:[0.2,0.0,0.0]", 16, 1, [(-3, 0, -3, 3, 0, 3, "honey_block")]),
    ("slime_block", "cow", (0.5, 4, 0.5), "", 30, 1, [(-3, 0, -3, 3, 0, 3, "slime_block")]),
    ("bed", "cow", (0.5, 4, 0.5), "", 20, 1, [(0, 0, 0, 0, 0, 0, "red_bed")]),
    ("soul_sand", "cow", (-2.5, 0.875, 0.5), "Motion:[0.6,0.0,0.0]", 8, 1, [(-6, 0, -3, 6, 0, 3, "soul_sand")]),
    ("step_up_slab", "cow", (-2.5, 0, 0.5), "Motion:[0.9,0.0,0.0]", 10, 1, [(-1, 0, -1, 1, 0, 1, "stone_slab")]),
    ("chicken_glide", "chicken", (0.5, 6, 0.5), "EggLayTime:9999", 20, 1, []),
    ("strider_on_lava", "strider", (0.5, 3, 0.5), "", 14, 1, LAVA),
    ("bubble_column", "zombie", (0.5, 2, 0.5), "", 14, 1, BUBBLES),
    ("levitation", "cow", MIDDLE, 'active_effects:[{id:"minecraft:levitation",duration:200,amplifier:1}]', 12, 1, []),
    ("slow_falling", "cow", (0.5, 6, 0.5), 'active_effects:[{id:"minecraft:slow_falling",duration:200}]', 12, 1, []),
    ("golem_fall", "iron_golem", (0.5, 5, 0.5), "", 16, 1, []),
    ("water_current", "zombie", (-2.5, 0, 0.5), "", 14, 2, CURRENT),
    ("wall_slide", "cow", (-1.5, 0, 0.5), "Motion:[0.6,0.42,0.3]", 14, 1, [(0, 0, -3, 0, 3, 3, "stone")]),
    ("baby_throw", "pig", MIDDLE, "Age:-20000,Motion:[0.4,0.42,0.2]", 16, 1, []),
    ("big_scale_fall", "cow", (0.5, 6, 0.5), "Motion:[0.1,0.0,0.0]", 14, 1, []),
    ("ladder", "zombie", (0.5, 3, 0.5), "Motion:[0.0,-0.5,0.0]", 12, 1, [(0, 0, 1, 0, 4, 1, "stone"), (0, 0, 0, 0, 4, 0, "ladder")]),
]


def _pos(ctx: ScenarioContext) -> list[float] | str:
    reply = ctx.query_data_get("entity @e[tag=t,limit=1]", "Pos")
    v = [float(x) for x in re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", reply)]
    if len(v) != 3:
        return "gone"
    return [round(a - o, 6) for a, o in zip(v, (ctx.ox, ctx.oy, ctx.oz))]


def _make(case: tuple) -> Scenario:
    name, mob, at, nbt, steps, every, blocks = case

    def run(ctx: ScenarioContext) -> None:
        ctx.cmd(f"gamemode creative {ctx.bot.username}")
        ctx.cmd(f"tp {ctx.bot.username} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 6.5}")
        ctx.ask("time set 18000")  # zombies would catch fire
        for b in blocks:
            ctx.fill(*b)
        ctx.summon(mob, *at, "{Tags:[t]," + STILL + ("," + nbt if nbt else "") + "}")
        path = []
        for _ in range(steps):
            ctx.step_ticks(every)
            path.append(_pos(ctx))
        ctx.record_check("path", path)
        ctx.record_check("health", ctx.query_data_get("entity @e[tag=t,limit=1]", "Health").split("(")[-1].split(",")[-1])

    return Scenario(id=f"mob_physics_{name}", category="mob_physics", description=f"{mob}: {name}", run_fn=run)


def get_scenarios() -> list[Scenario]:
    return [_make(c) for c in CASES]
