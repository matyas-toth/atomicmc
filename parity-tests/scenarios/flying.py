"""Things that fly by themselves, clouds, potions with effects of their own, and effects that outlive their bearer."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from scenarios.beasts import FOE, ME, sounds, yard
from scenarios.villagers import Yard

FOE1 = "@e[tag=foe,limit=1]"


def _tail(s: str) -> str:
    return s.rsplit(", ", 1)[-1]


def _pos(ctx: ScenarioContext, who: str) -> list[float] | None:
    lines = ctx.ask(f"data get entity {who} Pos")
    n = re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", lines[-1]) if lines else []
    return [round(float(v) - o, 4) for v, o in zip(n, (ctx.ox, ctx.oy, ctx.oz))] if len(n) == 3 else None


def _path(kind: str, nbt: str, ticks: int = 8, water: bool = False) -> Callable[[ScenarioContext], None]:
    """Where it goes, seen from where it was after its first step."""

    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx, "stone")
        if water:
            ctx.fill(-6, 0, -1, 6, 2, 2, "water")
        y.ask(f"summon {kind} {y.rel(-5.5, 1.5, 0.5)} {{{nbt}}}")
        line = []
        for _ in range(ticks + 2):
            ctx.step_ticks(1)
            p = _pos(ctx, f"@e[type={kind},limit=1]")
            if p and (not line or p != line[-1]):
                line.append(p)
        # What was made may have moved once more already.
        steps = [[round(b - a, 3) for a, b in zip(p, q)] for p, q in zip(line, line[1:])]
        y.check("moved", len(steps) >= 4)
        y.check("steps", steps[1:5] if len(steps) > 5 and abs(sum(map(abs, steps[0]))) >= 0 else steps[:4])

    return run


def _speeds(kind: str, nbt: str) -> Callable[[ScenarioContext], None]:
    """How fast it is against how fast it was, whichever tick it is."""

    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx, "stone")
        y.ask(f"summon {kind} {y.rel(-5.5, 1.5, 0.5)} {{{nbt}}}")
        seen = []
        for _ in range(7):
            ctx.step_ticks(1)
            n = re.findall(r"(-?\d+\.\d+(?:E-?\d+)?)d", y.get("Motion", f"@e[type={kind},limit=1]"))
            if len(n) == 3:
                seen.append(float(n[0]))
        y.check("ratio", [round(b - 0.95 * a, 4) for a, b in zip(seen, seen[1:])][:4] if "acceleration" in nbt or "skull" in kind or "fireball" in kind else [round(b / a, 4) for a, b in zip(seen, seen[1:]) if a][:4])
        y.check("power", _tail(y.get("acceleration_power", f"@e[type={kind},limit=1]")))

    return run


def _spit(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon husk {y.rel(2.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon llama_spit {y.rel(-1.5, 1.2, 0.5)} {{Motion:[1d,0d,0d]}}")
    ctx.step_ticks(12)
    y.check("nobodys", _tail(y.get("Health", FOE1)))
    y.ask(f"summon llama {y.rel(-5.5, 0, 0.5)} {{NoAI:1b,UUID:[I;5,6,7,8]}}")
    y.ask(f"summon llama_spit {y.rel(-1.5, 1.2, 0.5)} {{Motion:[1d,0d,0d],Owner:[I;5,6,7,8]}}")
    ctx.step_ticks(12)
    y.check("llamas", float(re.findall(r"([\d.]+)f", y.get("Health", FOE1))[-1]) < 900)
    y.check("gone", y.count("llama_spit"))


def _llama(ctx: ScenarioContext) -> None:
    y = yard(ctx)
    y.ask(f"summon husk {y.rel(4.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon llama {y.rel(-2.5, 0, 0.5)} {{Tags:[me]}}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    y.ask("damage @e[tag=me,limit=1] 1 mob_attack by @e[tag=foe,limit=1]")
    # Whether it hits is up to chance.
    y.check("spits", y.until(lambda: bool(sounds(ctx, "llama.spit")), 400, 5))


def _bullet(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon husk {y.rel(3.5, 0, 0.5)} {{Tags:[foe],UUID:[I;5,6,7,8],{FOE}}}")
    y.ask(f"summon shulker_bullet {y.rel(-3.5, 0.5, 0.5)} {{Target:[I;5,6,7,8],Dir:5,Steps:20,TXD:0.15d,TYD:0d,TZD:0d}}")
    ctx.step_ticks(2)
    b = "@e[type=shulker_bullet,limit=1]"
    y.check("target", _tail(y.get("Target[3]", b)))
    y.check("hits", y.until(lambda: y.count("shulker_bullet") == 0, 400, 5))
    y.check("health", _tail(y.get("Health", FOE1)))
    y.check("floats", _tail(y.get("active_effects[0].id", FOE1)))
    ctx.bot.events.clear()
    y.ask(f"summon shulker_bullet {y.rel(-3.5, 2.5, 0.5)} {{}}")
    y.check("falls", y.until(lambda: y.count("shulker_bullet") == 0, 200, 5))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "shulker_bullet"))


def _shulker(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    y.ask(f"summon shulker {y.rel(0.5, 0, 0.5)}")
    s = "@e[type=shulker,limit=1]"
    y.check("shoots", y.until(lambda: y.count("shulker_bullet") > 0, 300, 5))
    y.check("peek", _tail(y.get("Peek", s)))
    y.check("armor", y.ask(f"attribute {s} armor get")[-1:])
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "shulker.open", "shulker.shoot"))
    ctx.ask(f"gamemode creative {ME}")
    y.check("closes", y.until(lambda: _tail(y.get("Peek", s)) == "0b)", 200, 5))
    y.check("armor_closed", y.ask(f"attribute {s} armor get")[-1:])


def _shulker_moves(ctx: ScenarioContext) -> None:
    """Without anything to hold on to it goes somewhere else."""
    y = yard(ctx, "stone")
    y.ask(f"summon shulker {y.rel(0.5, 0, 0.5)} {{AttachFace:0b}}")
    ctx.step_ticks(3)
    y.put(0, -1, 0, "air")
    s = "@e[type=shulker,limit=1]"
    y.check("left", y.until(lambda: _pos(ctx, s) != [0.5, 0.0, 0.5], 400, 5))
    p = _pos(ctx, s)
    y.check("aligned", p is not None and all(abs(v % 1 - o) < 1e-6 for v, o in zip(p, (0.5, 0.0, 0.5))))
    ctx.bot.drain(0.1)
    y.check("sounds", sounds(ctx, "shulker.teleport"))
    y.put(0, -1, 0, "stone")


CLOUD = "potion_contents,Radius,RadiusPerTick,RadiusOnUse,Duration,WaitTime,ReapplicationDelay,DurationOnUse,potion_duration_scale".split(",")


def _breath(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon cow {y.rel(2.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon dragon_fireball {y.rel(-1.5, 0.6, 0.5)} {{Motion:[1d,0d,0d]}}")
    y.check("lands", y.until(lambda: y.count("area_effect_cloud") == 1, 60, 1))
    c = "@e[type=area_effect_cloud,limit=1]"
    for k in CLOUD:
        if k != "Radius":
            y.check(k, _tail(y.get(k, c)))
    y.check("at_the_cow", (_pos(ctx, c) or [0])[0])
    ctx.step_ticks(45)
    y.check("hurts", float((re.findall(r"([\d.]+)f", y.get("Health", FOE1)) or ["900"])[-1]) < 900)


def _lingers(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    for x in (0.5, 2.5, 6.5):
        y.ask(f"summon cow {y.rel(x, 0, 0.5)} {{Tags:[c{int(x)}],{FOE}}}")
    y.ask(f"summon lingering_potion {y.rel(0.5, 2.5, 0.5)} {{Item:{{id:lingering_potion,count:1,components:{{potion_contents:{{potion:swiftness}}}}}}}}")
    y.check("lands", y.until(lambda: y.count("area_effect_cloud") == 1, 60, 1))
    c = "@e[type=area_effect_cloud,limit=1]"
    for k in CLOUD:
        if k != "Radius":
            y.check(k, _tail(y.get(k, c)))
    ctx.step_ticks(20)
    y.check("on", [_tail(y.get("active_effects[0].id", f"@e[tag=c{k},limit=1]")) for k in (0, 2, 6)])
    n = re.findall(r"duration: (\d+)", y.get("active_effects", "@e[tag=c0,limit=1]"))
    y.check("duration", bool(n) and 850 < int(n[0]) <= 900)
    r = re.findall(r"([\d.]+)f", y.get("Radius", c))
    y.check("smaller", bool(r) and 1.8 < float(r[-1]) < 2.0)
    y.check("ends", y.until(lambda: y.count("area_effect_cloud") == 0, 700, 20))


def _cloud(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon cow {y.rel(0.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon spider {y.rel(1.5, 0, 0.5)} {{Tags:[spider],{FOE}}}")
    y.ask(f"summon zombie {y.rel(-0.5, 0, 0.5)} {{Tags:[zombie],{FOE}}}")
    y.ask(f"summon armor_stand {y.rel(0.5, 0, 1.5)}")
    y.ask(f"summon area_effect_cloud {y.rel(0.5, 0, 0.5)} {{Duration:100,WaitTime:5,Radius:3f,ReapplicationDelay:20,DurationOnUse:-10,potion_contents:{{custom_effects:[{{id:poison,duration:200,amplifier:1}},{{id:glowing,duration:60}}]}}}}")
    ctx.step_ticks(12)
    for t in ("foe", "spider", "zombie"):
        y.check(t, sorted(re.findall(r'id: "minecraft:(\w+)"', y.get("active_effects", f"@e[tag={t},limit=1]"))))
    y.check("less", _tail(y.get("Duration", "@e[type=area_effect_cloud,limit=1]")))
    ctx.step_ticks(20)
    y.check("again", _tail(y.get("Duration", "@e[type=area_effect_cloud,limit=1]")))


def _custom(ctx: ScenarioContext) -> None:
    """Potions with nothing but effects of their own."""
    y = yard(ctx, "stone")
    y.ask(f"summon cow {y.rel(0.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask(f"summon splash_potion {y.rel(0.5, 2.5, 0.5)} {{Item:{{id:splash_potion,count:1,components:{{potion_contents:{{custom_effects:[{{id:glowing,duration:400,amplifier:2}},{{id:infested,duration:-1}}]}}}}}}}}")
    y.check("breaks", y.until(lambda: y.count("splash_potion") == 0, 60, 1))
    ctx.step_ticks(1)
    y.check("effects", sorted(re.findall(r'id: "minecraft:(\w+)"', y.get("active_effects", FOE1))))


def _wills(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    ctx.ask("gamerule doMobLoot false")
    for name in ("oozing", "weaving", "wind_charged"):
        y.ask(f"summon cow {y.rel(0.5, 0, 0.5)} {{NoAI:1b,Tags:[{name}],Health:1f}}")
        y.ask(f"effect give @e[tag={name}] {name} 100 0")
        ctx.step_ticks(2)
        ctx.bot.events.clear()
        y.ask(f"damage @e[tag={name},limit=1] 5")
        ctx.step_ticks(10)
        before = y.count("slime")
        ctx.step_ticks(15)
        ctx.bot.drain(0.1)
        if name == "oozing":
            y.check(name, [before, y.count("slime"), _tail(y.get("Size", "@e[type=slime,limit=1]"))])
        elif name == "weaving":
            n = sum(any("pass" in s for s in y.ask(f"execute if block {y.rel(a, 0, b)} cobweb")) for a in (-1, 0, 1) for b in (-1, 0, 1))
            y.check(name, 2 <= n <= 3)
            ctx.fill(-2, 0, -2, 2, 2, 2, "air")
        else:
            y.check(name, sounds(ctx, "wind_burst"))
        y.ask("kill @e[type=!player]")
        ctx.step_ticks(22)


def _infested(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    y.ask(f"summon cow {y.rel(0.5, 0, 0.5)} {{Tags:[foe],{FOE}}}")
    y.ask("effect give @e[tag=foe] infested infinite 0")
    ctx.step_ticks(2)
    for _ in range(120):
        y.ask(f"damage {FOE1} 1")
        ctx.step_ticks(11)
        if y.count("silverfish"):
            break
    y.check("comes_out", y.count("silverfish") > 0)


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"flying_{name}", category="flying", description=f"Things that fly: {name.replace('_', ' ')}", run_fn=run)

    out = []
    for kind in ("fireball", "small_fireball", "wither_skull", "dragon_fireball"):
        out.append(make(kind, _speeds(kind, "Motion:[0.1d,0d,0d]")))
    out += [
        make("fireball_strong", _speeds("fireball", "Motion:[0.1d,0d,0d],acceleration_power:0.2d")),
        make("wind_charge", _path("wind_charge", "Motion:[0.6d,0d,0d]")),
        make("breeze_wind_charge", _path("breeze_wind_charge", "Motion:[0.6d,0d,0d]")),
        make("llama_spit", _path("llama_spit", "Motion:[0.6d,0.3d,0d]")),
        make("spit", _spit),
        make("llama", _llama),
        make("bullet", _bullet),
        make("shulker", _shulker),
        make("shulker_moves", _shulker_moves),
        make("breath", _breath),
        make("lingers", _lingers),
        make("cloud", _cloud),
        make("custom", _custom),
        make("wills", _wills),
        make("infested", _infested),
    ]
    return out
