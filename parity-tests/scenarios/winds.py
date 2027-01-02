"""Breezes and creakings, and the hearts creakings belong to."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import FOE, ME, poses, sounds, told, yard
from scenarios.villagers import Yard

B = "@e[type=breeze,limit=1]"
C = "@e[type=creaking,limit=1]"
FOE1 = "@e[tag=foe,limit=1]"


def _memories(y: Yard, who: str) -> list[str]:
    return sorted(set(re.findall(r"minecraft:(\w+)", y.get("Brain.memories", who))))


def _breeze_fights(ctx: ScenarioContext) -> None:
    """Against a golem, which it goes for as it does for players."""
    y = yard(ctx, "stone")
    # Near enough to hear it in every corner
    ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    y.ask(f"summon iron_golem {y.rel(-4.5, 0, 0.5)} {{NoAI:1b,Tags:[foe],{FOE}}}")
    y.ask(f"summon breeze {y.rel(5.5, 0, 0.5)}")
    y.check("shoots", y.until(lambda: 16 in poses(ctx), 600, 5))
    y.check("jumps", y.until(lambda: 6 in poses(ctx) and 17 in poses(ctx), 1200, 10))
    y.check("slides", y.until(lambda: 15 in poses(ctx), 2400, 10))
    y.check("hurts", y.until(lambda: float((re.findall(r"([\d.]+)f", y.get("Health", FOE1)) or ["900"])[-1]) < 900, 1200, 10))
    # Whether it has landed from its last jump by now is anybody's guess.
    heard = lambda: sounds(ctx, "breeze.shoot", "breeze.inhale", "breeze.jump", "breeze.charge", "breeze.slide")
    y.until(lambda: len(heard()) == 5, 2400, 10)
    y.check("sounds", heard())


def _breeze_alone(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon breeze {y.rel(0.5, 0, 0.5)}")
    ctx.step_ticks(5)
    y.check("memories", _memories(y, B))
    y.check("slides", y.until(lambda: 15 in poses(ctx), 1200, 10))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "breeze.shoot", "breeze.jump", "breeze.slide"))


def _breeze_deflects(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon breeze {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[foe]}}")
    for kind, nbt in (("arrow", "Motion:[1d,0d,0d]"), ("snowball", "Motion:[1d,0d,0d]"), ("small_fireball", "Motion:[1d,0d,0d],acceleration_power:0d"), ("wind_charge", "Motion:[1d,0d,0d],acceleration_power:0d")):
        ctx.bot.events.clear()
        y.ask(f"summon {kind} {y.rel(-3.5, 1.2, 0.5)} {{{nbt},NoGravity:1b}}")
        ctx.step_ticks(4)
        l = [float(v) for v in re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", y.get("Motion", f"@e[type={kind},limit=1]"))]
        ctx.bot.drain(0.1)
        y.check(kind, [[round(v, 2) for v in l], sounds(ctx, "deflect"), y.get("Health", FOE1)[-8:]])
        y.ask(f"kill @e[type={kind}]")
        ctx.step_ticks(2)


def _breeze_falls(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon breeze {y.rel(0.5, 8, 0.5)} {{Tags:[foe]}}")
    ctx.step_ticks(40)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "breeze.land", "generic"))
    y.check("health", y.get("Health", FOE1))
    y.ask(f"summon breeze {y.rel(2.5, 0, 0.5)} {{Tags:[other],NoAI:1b}}")
    y.ask("damage @e[tag=foe,limit=1] 5 mob_attack by @e[tag=other,limit=1]")
    y.check("by_its_own", y.get("Health", FOE1))
    y.ask("damage @e[tag=foe,limit=1] 5 mob_attack")
    y.check("by_nobody", y.get("Health", FOE1))


def _look(ctx: ScenarioContext, yaw: float, x: float = 0.5, z: float = -5.5) -> None:
    ctx.ask(f"tp {ME} {ctx.ox + x} {ctx.oy} {ctx.oz + z} {yaw} 0")


def _creaking_stops(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone", 18000)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    _look(ctx, 180.0)
    y.ask(f"summon creaking {y.rel(0.5, 0, 5.5)}")
    ctx.step_ticks(25)
    ctx.bot.events.clear()
    _look(ctx, 0.0)
    ctx.step_ticks(3)
    at = y.get("Pos", C)
    ctx.step_ticks(60)
    y.check("stays", y.get("Pos", C) == at)
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "creaking.activate", "creaking.freeze"))
    ctx.bot.events.clear()
    _look(ctx, 180.0)
    y.check("strikes", y.until(lambda: 4 in told(ctx, 4), 400, 5))
    ctx.bot.drain(0.1)
    y.check("after", sounds(ctx, "creaking.unfreeze", "creaking.attack"))
    ctx.bot.events.clear()
    ctx.ask(f"gamemode creative {ME}")
    ctx.step_ticks(30)
    ctx.bot.drain(0.1)
    y.check("lets_go", sounds(ctx, "creaking.deactivate"))


def _creaking_glass(ctx: ScenarioContext) -> None:
    """Glass does not help against being seen, stone does, and neither does a pumpkin on the head."""
    y = yard(ctx, "stone", 18000)
    for name, wall, hat in (("glass", "glass", ""), ("stone", "stone", ""), ("pumpkin", "air", "carved_pumpkin")):
        y.ask("kill @e[type=creaking]")
        ctx.step_ticks(22)
        ctx.fill(-3, 0, 0, 3, 3, 0, wall)
        ctx.ask(f"gamemode survival {ME}")
        ctx.ask(f"item replace entity {ME} armor.head with {hat or 'air'}")
        _look(ctx, 0.0)
        ctx.bot.events.clear()
        y.ask(f"summon creaking {y.rel(0.5, 0, 4.5)} {{Tags:[c]}}")
        ctx.step_ticks(25)
        ctx.bot.drain(0.1)
        y.check(name, sounds(ctx, "creaking.activate"))
        ctx.ask(f"gamemode creative {ME}")
        ctx.fill(-3, 0, 0, 3, 3, 0, "air")
        ctx.step_ticks(2)
    ctx.ask(f"clear {ME}")


def _creaking_dies(ctx: ScenarioContext) -> None:
    """One without a heart is as frail as it looks."""
    y = yard(ctx, "stone", 18000)
    y.ask(f"summon creaking {y.rel(0.5, 0, 2.5)}")
    ctx.step_ticks(2)
    y.check("health", y.get("Health", C))
    ctx.bot.events.clear()
    y.ask(f"damage {C} 1 player_attack by {ME}")
    ctx.step_ticks(30)
    y.check("gone", y.count("creaking"))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "creaking.death", "creaking.sway"))


def _heart(ctx: ScenarioContext, time: int = 18000, near: bool = False) -> Yard:
    y = yard(ctx, "stone", time)
    if near:
        # In the middle, to hear it wherever it comes up, which may be at once.
        ctx.ask(f"tp {ME} {y.rel(0.5, 0, 0.5)}")
    ctx.ask("gamerule doMobSpawning true")
    for dy, b in ((0, "pale_oak_log"), (1, "creaking_heart"), (2, "pale_oak_log")):
        y.put(3, dy, 3, b)
    ctx.step_ticks(2)
    return y


def _heart_wakes(ctx: ScenarioContext) -> None:
    y = _heart(ctx, near=True)
    y.check("state", ctx.get_block(3, 1, 3))
    y.put(3, 0, 2, "stone")
    y.put(3, 1, 2, "comparator[facing=south]")
    y.check("comes", y.until(lambda: y.count("creaking") == 1, 400, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "creaking.spawn", "creaking_heart.spawn"))
    y.check("home", y.get("home_pos", C).rsplit(", [", 1)[-1])
    ctx.step_ticks(6)
    out = y.ask(f"data get block {y.rel(3, 1, 2)} OutputSignal")[-1:]
    y.check("signal", bool(out) and int(re.findall(r"(\d+)\)$", out[0])[0]) > 0)
    ctx.bot.events.clear()
    y.ask(f"damage {C} 5 player_attack by {ME}")
    ctx.step_ticks(3)
    ctx.bot.drain(0.1)
    y.check("sways", [y.count("creaking"), told(ctx, 66), sounds(ctx, "creaking.sway", "resin", "heart.hurt")])
    y.ask(f"damage {C} 5 generic")
    ctx.step_ticks(1)
    y.check("harmless", y.count("creaking"))
    ctx.bot.events.clear()
    y.ask("time set 1000")
    y.check("goes", y.until(lambda: y.count("creaking") == 0, 200, 5))
    ctx.step_ticks(30)
    y.check("by_day", ctx.get_block(3, 1, 3))
    ctx.bot.drain(0.1)
    y.check("death", sounds(ctx, "creaking.death", "creaking.twitch"))


def _heart_breaks(ctx: ScenarioContext) -> None:
    y = _heart(ctx)
    y.check("comes", y.until(lambda: y.count("creaking") == 1, 400, 5))
    ctx.bot.events.clear()
    y.put(3, 1, 3, "air")
    ctx.step_ticks(2)
    y.check("gone", y.count("creaking"))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "creaking.death", "creaking.twitch"))


def _heart_mined(ctx: ScenarioContext) -> None:
    y = _heart(ctx)
    y.check("comes", y.until(lambda: y.count("creaking") == 1, 400, 5))
    ctx.ask(f"tp {ME} {y.rel(1.5, 0, 1.5)}")
    ctx.bot.events.clear()
    ctx.bot.send_dig(*ctx.abs_pos(3, 1, 3), 0)
    ctx.step_ticks(3)
    y.check("block", ctx.get_block(3, 1, 3))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "creaking.death", "creaking.twitch"))
    y.check("told", told(ctx, 3))
    ctx.bot.events.clear()
    ctx.step_ticks(60)
    ctx.bot.drain(0.1)
    y.check("then", [y.count("creaking"), sounds(ctx, "creaking.death")])


def _heart_rests(ctx: ScenarioContext) -> None:
    """By day, without logs and with the wrong ones."""
    y = _heart(ctx, 1000)
    y.check("day", ctx.get_block(3, 1, 3))
    ctx.step_ticks(60)
    y.check("nobody", y.count("creaking"))
    y.put(3, 2, 3, "oak_log")
    ctx.step_ticks(30)
    y.check("uprooted", ctx.get_block(3, 1, 3))
    y.put(3, 2, 3, "pale_oak_log[axis=x]")
    ctx.step_ticks(30)
    y.check("across", ctx.get_block(3, 1, 3))
    y.put(3, 2, 3, "stripped_pale_oak_wood")
    ctx.step_ticks(3)
    y.check("stripped", ctx.get_block(3, 1, 3))


def _put_back(run: Callable[[ScenarioContext], None]) -> Callable[[ScenarioContext], None]:
    def both(ctx: ScenarioContext) -> None:
        run(ctx)
        ctx.ask("gamerule doMobSpawning false")
        ctx.ask("kill @e[type=!player]")

    return both


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"winds_{name}", category="winds", description=f"Breezes and creakings: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("breeze_fights", _breeze_fights),
        make("breeze_alone", _breeze_alone),
        make("breeze_deflects", _breeze_deflects),
        make("breeze_falls", _breeze_falls),
        make("creaking_stops", _creaking_stops),
        make("creaking_glass", _creaking_glass),
        make("creaking_dies", _creaking_dies),
        make("heart_wakes", _put_back(_heart_wakes)),
        make("heart_breaks", _put_back(_heart_breaks)),
        make("heart_mined", _put_back(_heart_mined)),
        make("heart_rests", _put_back(_heart_rests)),
    ]
