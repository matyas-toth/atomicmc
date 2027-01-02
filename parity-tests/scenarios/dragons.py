"""The ender dragon, by itself and in the fight for the End."""

from __future__ import annotations

import math
import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import ME, sounds, told, yard
from scenarios.portals import _settle
from scenarios.villagers import Yard

D = "@e[type=ender_dragon,limit=1]"


def _hp(y: Yard) -> float:
    l = re.findall(r"([\d.]+)f", y.get("Health", D))
    return round(float(l[-1]), 2) if l else -1.0


def _phase(y: Yard) -> int:
    l = re.findall(r"(\d+)\)", y.get("DragonPhase", D))
    return int(l[-1]) if l else -1


def _hurt(ctx: ScenarioContext) -> None:
    """How much of what reaches it, sitting and flying."""
    y = yard(ctx, "stone")
    y.ask("gamerule mobGriefing false")
    y.ask(f"summon husk {y.rel(-5.5, 0, -5.5)} {{NoAI:1b,Tags:[u]}}")
    for name, phase in (("hovers", 10), ("holds", 0), ("sits", 6), ("dies", 9)):
        for what, line in (
            ("player", f"20 player_attack by {ME}"),
            ("mob", "20 mob_attack by @e[tag=u,limit=1]"),
            ("nobody", "20 generic"),
            ("explosion", "20 explosion"),
            ("little", f"0.01 player_attack by {ME}"),
        ):
            y.ask(f"summon ender_dragon {y.rel(0.5, 4, 0.5)} {{NoAI:1b,DragonPhase:{phase}}}")
            ctx.step_ticks(2)
            y.check(f"{name}_{what}", [y.ask(f"damage {D} {line}"), _hp(y), _phase(y)])
            y.ask(f"kill {D}")
            ctx.step_ticks(1)
    y.ask("gamerule mobGriefing true")


def _enough(ctx: ScenarioContext) -> None:
    """A quarter of its health while it sits makes it leave; the last blow in flight does not kill."""
    y = yard(ctx, "stone")
    y.ask(f"summon ender_dragon {y.rel(0.5, 4, 0.5)} {{NoAI:1b,DragonPhase:6}}")
    for i in range(5):
        y.ask(f"damage {D} 60 player_attack by {ME}")
        ctx.step_ticks(22)
        y.check(f"sitting_{i}", [_hp(y), _phase(y)])
    y.ask(f"damage {D} 2000 player_attack by {ME}")
    y.check("last", [_hp(y), _phase(y)])
    y.ask(f"kill {D}")
    ctx.step_ticks(2)
    y.check("gone", y.count("ender_dragon"))


def _dies(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask("gamerule mobGriefing false")
    y.ask(f"summon ender_dragon {y.rel(0.5, 6, 0.5)} {{DragonPhase:10,Health:5f}}")
    ctx.step_ticks(3)
    ctx.bot.events.clear()
    y.ask(f"damage {D} 100 player_attack by {ME}")
    y.check("struck", [_hp(y), _phase(y)])
    ctx.step_ticks(20)
    ctx.bot.drain(0.1)
    y.check("told", told(ctx, 3, 60))
    y.check("events", sorted({e["event_id"] for e in ctx.bot.events if e["type"] == "level_event"}))
    y.check("time", y.get("DragonDeathTime", D))
    y.check("rises", y.get("Pos", D).split(", ")[1:2])
    y.check("no_orbs", y.count("experience_orb"))
    ctx.step_ticks(145)
    y.check("orbs", y.count("experience_orb") > 0)
    ctx.step_ticks(40)
    y.check("gone", y.count("ender_dragon"))
    y.ask("gamerule mobGriefing true")


def _pushes(ctx: ScenarioContext) -> None:
    """Its wings throw things about, and its head bites; hovering it only throws."""
    y = yard(ctx, "stone")
    y.ask("gamerule mobGriefing false")
    for name, phase in (("hovers", 10),):
        y.ask(f"summon ender_dragon {y.rel(0.5, 0, 0.5)} {{DragonPhase:{phase}}}")
        for x, z, tag in ((5.0, 0.5, "wing"), (0.5, -6.0, "head"), (0.5, 7.5, "tail")):
            y.ask(f"summon iron_golem {y.rel(x, 0, z)} {{Tags:[{tag}],PersistenceRequired:1b}}")
        ctx.step_ticks(3)
        for tag in ("wing", "head", "tail"):
            l = re.findall(r"([\d.]+)f", y.get("Health", f"@e[tag={tag},limit=1]"))
            y.check(f"{name}_{tag}", l[-1:])
        l = [float(v) for v in re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", y.get("Pos", "@e[tag=wing,limit=1]"))]
        y.check(f"{name}_thrown", len(l) == 3 and math.hypot(l[0] - ctx.ox - 5.0, l[2] - ctx.oz - 0.5) > 1)
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)
    y.ask("gamerule mobGriefing true")


def _breaks(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"fill {y.rel(-3, 0, -3)} {y.rel(3, 4, 3)} oak_planks")
    y.ask(f"fill {y.rel(-3, 0, 0)} {y.rel(3, 4, 0)} obsidian")
    y.ask(f"summon ender_dragon {y.rel(0.5, 0, 0.5)} {{DragonPhase:10}}")
    ctx.bot.events.clear()
    ctx.step_ticks(2)
    ctx.bot.drain(0.1)
    left = [ctx.get_block(x, h, z).split(":")[-1] for h in range(5) for x in range(-3, 4) for z in (-3, -1, 0, 1, 3)]
    y.check("planks", left.count("oak_planks"))
    y.check("obsidian", left.count("obsidian"))
    y.check("told", sorted({e["event_id"] for e in ctx.bot.events if e["type"] == "level_event"}))
    y.check("drops", y.count("item"))
    y.ask("kill @e[type=!player]")
    ctx.step_ticks(2)


def _end(ctx: ScenarioContext) -> None:
    """The whole fight, twice over."""
    ask = ctx.ask
    y = Yard(ctx, 6000)
    ask(f"gamemode creative {ME}")
    ctx.bot.events.clear()
    ask("execute in the_end run setblock 14 90 0 bedrock")
    ask(f"execute in the_end run tp {ME} 14.5 91 0.5")
    _settle(ctx, "the_end")
    ran = lambda s: ask(f"execute in the_end run {s}")
    has = lambda x, h, z, b: any("pass" in l or "conditional" in l and "fail" not in l for l in ran(f"execute if block {x} {h} {z} {b}"))
    n = lambda kind, more="": y.count(kind, more)
    events = lambda *ids: sorted({e["event_id"] for e in ctx.bot.events if e["type"] == "level_event" and e["event_id"] in ids})
    bars = lambda: [e for e in ctx.bot.events if e["type"] == "boss_event"]

    def until(test: Callable[[], bool], ticks: int, every: int = 10) -> bool:
        for _ in range(0, ticks, every):
            if test():
                return True
            ctx.step_ticks(every)
        return test()

    y.check("comes", until(lambda: n("ender_dragon") == 1, 2000, 20))
    until(lambda: bool(bars()) and n("end_crystal") == 10, 1000)
    ctx.bot.drain(0.2)
    first = [e for e in bars() if e["action"] == "add" or e["action"] == 0][-1:]
    y.check("bar", [{k: v for k, v in e.items() if k not in ("uuid", "id", "type", "t", "time")} for e in first])
    y.check("crystals", n("end_crystal"))
    top = next((h for h in range(90, 40, -1) if has(0, h, 0, "bedrock")), 0)
    y.check("fountain", [top, [[x, z] for x in range(-3, 4) for z in range(-3, 4) if has(x, top - 3, z, "bedrock")]])
    y.check("closed", [has(1, top - 3, 0, "air"), has(1, top - 1, 0, "wall_torch[facing=east]")])
    y.check("holds", until(lambda: _phase(y) == 0, 200))
    ask("kill @e[type=end_crystal]")
    y.check("lands", until(lambda: _phase(y) in (3, 6), 20000, 20))
    y.check("sits", until(lambda: _phase(y) == 6, 600, 5))
    y.check("leaves", until(lambda: _phase(y) in (4, 0), 400, 5))
    until(lambda: _phase(y) == 0, 2000, 20)
    ctx.bot.events.clear()
    ask(f"damage {D} 2000 player_attack by {ME}")
    y.check("beaten", [_hp(y), _phase(y)])
    y.check("falls", until(lambda: 1028 in events(1028), 3000, 10))
    y.check("not_yet", has(1, top - 3, 0, "end_portal"))
    y.check("gone", until(lambda: has(1, top - 3, 0, "end_portal"), 400, 10))
    y.check("orbs", n("experience_orb") > 0)
    y.check("no_bar", [e["action"] for e in bars()][-1:])
    y.check("open", [[x, z] for x in range(-3, 4) for z in range(-3, 4) if has(x, top - 3, z, "end_portal")])
    y.check("egg", has(0, top + 1, 0, "dragon_egg"))
    at = [(math.floor(96 * math.cos(2 * (-math.pi + math.pi / 20 * i))), math.floor(96 * math.sin(2 * (-math.pi + math.pi / 20 * i)))) for i in range(20)]
    y.check("gateway", [i for i, (x, z) in enumerate(at) if has(x, 75, z, "end_gateway")])
    # Four crystals bring it back.
    ask(f"clear {ME}")
    ask(f"item replace entity {ME} weapon.mainhand with end_crystal 8")
    # From where it stands: next to the fountain one falls into it.
    ask(f"attribute {ME} block_interaction_range base set 64")
    ran("fill -4 %d -4 4 %d 4 air replace fire" % (top - 2, top - 2))
    # Nothing may lie where a crystal goes.
    ask("kill @e[type=experience_orb]")
    ask("kill @e[type=item]")
    ctx.step_ticks(3)
    ctx.bot.events.clear()
    for x, z in ((3, 0), (-3, 0), (0, 3), (0, -3)):
        ctx.bot.send_place(x, top - 3, z, face=1)
        ctx.step_ticks(2)
    y.check("placed", n("end_crystal"))
    ctx.step_ticks(5)
    y.check("beams", y.get("beam_target", "@e[type=end_crystal,limit=1]"))
    y.check("shut", has(1, top - 3, 0, "end_portal"))
    y.check("returns", until(lambda: n("ender_dragon") == 1, 1200, 20))
    ctx.bot.drain(0.2)
    y.check("told_again", events(3000, 3001))
    y.check("towers", n("end_crystal"))
    y.check("safe", n("end_crystal", ",nbt={Invulnerable:1b}"))
    ask(f"kill {D}")
    ctx.step_ticks(3)
    y.check("no_egg", has(0, top + 2, 0, "dragon_egg"))
    y.check("gateways", [i for i, (x, z) in enumerate(at) if has(x, 75, z, "end_gateway")])
    ask(f"attribute {ME} block_interaction_range base reset")
    ask(f"execute in overworld run tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz + 0.5}")
    ask("kill @e[type=!player]")
    _settle(ctx, "overworld")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"dragons_{name}", category="dragons", description=f"Ender dragons: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("hurt", _hurt),
        make("enough", _enough),
        make("dies", _dies),
        make("pushes", _pushes),
        make("breaks", _breaks),
        make("end", _end),
    ]
