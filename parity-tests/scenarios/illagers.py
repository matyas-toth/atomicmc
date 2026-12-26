"""Illagers: patrols behind a leader, spells, raids from the omen to the hero, and wandering traders."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog
from scenarios.villagers import Yard

RAIDERS = ("pillager", "vindicator", "evoker", "witch", "ravager")
ME = "OracleA"


def _sounds(ctx: ScenarioContext, start: int, *words: str) -> list[str]:
    seen = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events[start:] if e["type"] == "sound"}
    return sorted(s for s in seen if any(w in s for w in words))


def _evoker_summons(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    y.ask(f"summon iron_golem {y.rel(3, 0, 3)} {{NoAI:1b,Tags:[g],PlayerCreated:1b}}")
    start = len(ctx.bot.events)
    y.ask(f"summon evoker {y.rel(-3, 0, -3)} {{Tags:[e],PersistenceRequired:1b}}")
    y.check("vexes", y.until(lambda: y.count("vex") >= 3, 1200))
    y.check("sounds", _sounds(ctx, start, "prepare_summon", "cast_spell"))
    vex = "@e[type=vex,limit=1,sort=nearest]"
    y.check("bound", re.sub(r"-?\d+", "n", y.get("bound_pos", vex)))
    life = re.findall(r"(\d+)", y.get("life_ticks", vex))
    y.check("life", bool(life) and 0 < int(life[-1]) <= 2400)
    y.check("owned", "nothing_found" not in y.get("owner", vex))
    y.check("held", y.get("equipment.mainhand", vex))
    y.ask("effect give @e[tag=g] resistance infinite 4")
    y.check("fangs", y.until(lambda: y.count("evoker_fangs") > 0 or bool(_sounds(ctx, start, "prepare_attack")), 1200, 10))


def _evoker_bites(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    y.ask(f"summon iron_golem {y.rel(5, 0, 5)} {{NoAI:1b,Tags:[g],Health:100f}}")
    y.ask(f"summon evoker {y.rel(0, 0, 5)} {{Tags:[e],PersistenceRequired:1b}}")
    y.check("hurts", y.until(lambda: "100.0f" not in y.get("Health", "@e[tag=g,limit=1]"), 2400))


def _wololo(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    y.ask(f"summon sheep {y.rel(3, 0, 3)} {{NoAI:1b,Color:11b,Tags:[blue]}}")
    y.ask(f"summon sheep {y.rel(3, 0, 6)} {{NoAI:1b,Color:4b,Tags:[yellow]}}")
    start = len(ctx.bot.events)
    y.ask(f"summon evoker {y.rel(0, 0, 0)} {{Tags:[e],PersistenceRequired:1b}}")
    y.check("red", y.until(y.reads("Color", "14b", "@e[tag=blue,limit=1]"), 1200))
    y.check("yellow", y.get("Color", "@e[tag=yellow,limit=1]"))
    y.check("sounds", _sounds(ctx, start, "prepare_wololo", "cast_spell"))
    ctx.ask("gamerule mobGriefing false")
    y.ask("data merge entity @e[tag=blue,limit=1] {Color:11b}")
    ctx.step_ticks(400)
    y.check("left_alone", y.get("Color", "@e[tag=blue,limit=1]"))


def _illusioner(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    y.ask(f"summon iron_golem {y.rel(6, 0, 6)} {{NoAI:1b,Tags:[g],PlayerCreated:1b}}")
    start = len(ctx.bot.events)
    y.ask(f"summon illusioner {y.rel(-5, 0, -5)} {{Tags:[e],PersistenceRequired:1b}}")
    y.check("vanishes", y.until(y.reads("active_effects", "invisibility", "@e[tag=e,limit=1]"), 1200))
    y.check("sounds", _sounds(ctx, start, "prepare_mirror", "cast_spell"))
    y.check("arrows", y.until(lambda: y.count("arrow") > 0, 1200, 10))


def _patrol(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 18000)
    to = f"[I;{ctx.ox + 107},{ctx.oy},{ctx.oz + 107}]"
    y.ask(f"summon pillager {y.rel(-6, 0, -6)} {{PersistenceRequired:1b,PatrolLeader:1b,Patrolling:1b,Tags:[lead],patrol_target:{to}}}")
    y.ask(f"summon pillager {y.rel(-6, 0, -4)} {{PersistenceRequired:1b,Tags:[a]}}")
    y.ask(f"summon vindicator {y.rel(-4, 0, -6)} {{PersistenceRequired:1b,Tags:[b]}}")
    for who in ("a", "b"):
        y.check(f"{who}_follows", y.until(y.reads("Patrolling", "1b", f"@e[tag={who},limit=1]"), 1200))
        y.check(f"{who}_has_a_target", y.has("patrol_target", f"@e[tag={who},limit=1]")())
    y.ask("kill @e[tag=a]")
    y.ask("kill @e[tag=b]")
    y.check("gives_up", y.until(y.reads("Patrolling", "0b", "@e[tag=lead,limit=1]"), 1200))


def _born(ctx: ScenarioContext) -> None:
    """What they are born with, apart from the odds."""
    y = Yard(ctx, 18000)
    for kind in RAIDERS + ("illusioner",):
        y.ask(f"summon {kind} {y.rel(3, 0, 3)} {{NoAI:1b,PatrolLeader:0b,Tags:[n]}}")
        y.check(kind, [y.get(p, "@e[tag=n,limit=1]") for p in ("CanJoinRaid", "Wave", "Patrolling", "RaidId", "patrol_target")])
        y.ask("kill @e[tag=n]")


def _bars(ctx: ScenarioContext, start: int) -> list[dict]:
    return [e for e in ctx.bot.events[start:] if e["type"] == "boss_event"]


def _alive(y: Yard) -> dict[str, int]:
    return {k: n for k in RAIDERS if (n := y.count(k, ",distance=..90"))}


def _village(y: Yard) -> bool:
    ctx = y.ctx
    ctx.ask(f"fill {y.rel(-24, -1, -24)} {y.rel(24, -1, 24)} stone")
    ctx.ask(f"fill {y.rel(-8, 0, -8)} {y.rel(8, 4, 8)} air")
    y.put(2, 0, 2, "composter")
    y.villager(3.5, 3.5, "Invulnerable:1b,Tags:[v]")
    return y.until(y.has("Brain.memories.minecraft:job_site"), 1200)


def _omen(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    ctx.ask("gamerule disableRaids true")
    y.ask(f"effect give {ME} bad_omen 100 2")
    ctx.step_ticks(5)
    y.check("nobody_here", y.get("active_effects", ME).count("bad_omen"))
    y.check("village", _village(y))
    ctx.step_ticks(5)
    seen = y.get("active_effects", ME)
    y.check("raid_omen", re.findall(r"minecraft:\w+_omen", seen))
    y.check("amplifier", re.findall(r"amplifier: (\d+)b", seen))
    ctx.step_ticks(610)
    y.check("over", re.findall(r"minecraft:\w+_omen", y.get("active_effects", ME)))
    y.check("no_raid", _bars(ctx, 0))


def _raid(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.check("village", _village(y))
    ctx.ask("scoreboard objectives add won minecraft.custom:minecraft.raid_win")
    ctx.ask("scoreboard objectives add began minecraft.custom:minecraft.raid_trigger")
    ctx.ask(f"effect give {ME} bad_omen 100 0")
    start = len(ctx.bot.events)
    y.check("begins", y.until(lambda: bool(_bars(ctx, start)), 1200))
    y.check("bar", [{k: v for k, v in b.items() if k != "tick"} for b in _bars(ctx, start)[:1]])
    y.check("began", ctx.ask(f"scoreboard players get {ME} began"))
    for wave in range(1, 4):
        ok = y.until(lambda: sum(_alive(y).values()) >= 3, 1200)
        ctx.step_ticks(3)
        got = _alive(y)
        # Easy: one pillager or vindicator more now and then
        least = {1: {"pillager": 4}, 2: {"vindicator": 2, "pillager": 3}, 3: {"pillager": 3, "ravager": 1}}[wave]
        y.check(f"wave_{wave}", [ok, all(got.get(k, 0) >= n for k, n in least.items())])
        y.check(f"wave_{wave}_counts", all(least.get(k, 0) <= n <= least.get(k, 0) + 1 for k, n in got.items()))
        y.check(f"wave_{wave}_banner", y.count("#raiders", ",distance=..90,nbt={PatrolLeader:1b}"))
        y.check(f"wave_{wave}_wave", y.count("#raiders", f",distance=..90,nbt={{Wave:{wave}}}") == sum(got.values()))
        y.check(f"wave_{wave}_horn", _sounds(ctx, start, "raid.horn"))
        start = len(ctx.bot.events)
        for _ in range(12):
            if not _alive(y):
                break
            ctx.ask(f"execute as @e[type=#raiders,distance=..90] run damage @s 1000 player_attack by {ME}")
            ctx.step_ticks(5)
    y.check("wins", y.until(y.has("active_effects", ME), 400))
    ctx.step_ticks(45)
    y.check("hero", re.findall(r"minecraft:\w+|amplifier: \d+b|show_\w+: \d+b", y.get("active_effects", ME)))
    y.check("won", ctx.ask(f"scoreboard players get {ME} won"))
    y.check("names", sorted({str(b["name"]) for b in _bars(ctx, start) if b.get("name")}))
    start = len(ctx.bot.events)
    y.check("bar_goes", y.until(lambda: any(b["action"] == 1 for b in _bars(ctx, start)), 1200))
    ctx.ask("scoreboard objectives remove won")
    ctx.ask("scoreboard objectives remove began")


def _raid_lost(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.check("village", _village(y))
    ctx.ask(f"effect give {ME} bad_omen 100 0")
    start = len(ctx.bot.events)
    y.check("comes", y.until(lambda: sum(_alive(y).values()) >= 4, 2400))
    ctx.ask("kill @e[tag=v]")
    y.put(2, 0, 2, "air")
    y.check("lost", y.until(lambda: any("defeat" in str(b.get("name")) for b in _bars(ctx, start)), 1200))
    y.check("cheers", y.until(lambda: bool(_sounds(ctx, start, "celebrate")), 1200))


def _trader(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    start = len(ctx.bot.events)
    y.ask(f"summon wandering_trader {y.rel(3, 0, 3)} {{PersistenceRequired:1b,Tags:[t],DespawnDelay:100000}}")
    ctx.step_ticks(60)
    y.check("day", y.get("active_effects", "@e[tag=t,limit=1]"))
    ctx.ask("time set 18000")
    y.check("night", y.until(y.reads("active_effects", "invisibility", "@e[tag=t,limit=1]"), 400))
    ctx.step_ticks(3)
    y.check("hand", y.get("equipment", "@e[tag=t,limit=1]"))
    y.check("sounds", _sounds(ctx, start, "disappeared", "drink"))
    ctx.step_ticks(60)
    ctx.ask("time set 6000")
    start = len(ctx.bot.events)
    y.check("morning", y.until(lambda: not y.has("active_effects", "@e[tag=t,limit=1]")(), 400))
    ctx.step_ticks(3)
    y.check("morning_sounds", _sounds(ctx, start, "reappeared", "drink"))
    y.ask("data merge entity @e[tag=t,limit=1] {DespawnDelay:30}")
    y.check("leaves", y.until(lambda: y.count("wandering_trader") == 0, 200))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        kw.setdefault("difficulty", "easy")

        def safe(ctx: ScenarioContext) -> None:
            ctx.ask(f"gamemode creative {ME}")
            run(ctx)

        return Scenario(id=f"illager_{name}", category="illagers", description=f"Illagers: {name.replace('_', ' ')}", run_fn=safe, **kw)

    return [
        make("evoker_summons", _evoker_summons),
        make("evoker_bites", _evoker_bites),
        make("wololo", _wololo),
        make("illusioner", _illusioner),
        make("patrol", _patrol),
        make("born", _born),
        make("omen", _omen),
        make("raid", _raid),
        make("raid_lost", _raid_lost),
        make("trader", _trader),
    ]
