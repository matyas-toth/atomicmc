"""The warden: coming up, hearing, smelling, roaring, fighting and going away again."""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext
from harness.registries import get_catalog
from scenarios.beasts import swept
from scenarios.villagers import Yard

ME = "OracleA"
W = "@e[type=warden,limit=1]"
POSES = {0: "standing", 11: "roaring", 12: "sniffing", 13: "emerging", 14: "digging"}


def _sounds(ctx: ScenarioContext, *words: str, start: int = 0) -> list[str]:
    seen = {get_catalog().sound_name(e["sound"]) for e in ctx.bot.events[start:] if e["type"] == "sound"}
    return sorted(s for s in seen if "warden" in s and "ambient" not in s and "step" not in s and (not words or any(w in s for w in words)))


def _events(ctx: ScenarioContext) -> list[int]:
    return sorted({e["status"] for e in ctx.bot.events if e["type"] == "entity_event" and e["status"] in (4, 61, 62)})


def _anger(y: Yard) -> list[int]:
    return [int(n) for n in re.findall(r"anger: (\d+)", y.get("anger.suspects", W))]


def _memories(y: Yard) -> list[str]:
    return sorted(set(re.findall(r"minecraft:(\w+)", y.get("Brain.memories", W))))


def _yard(ctx: ScenarioContext) -> Yard:
    ctx.ask("difficulty normal")
    swept(ctx)
    y = Yard(ctx, 3000)
    ctx.ask(f"gamemode creative {ME}")
    ctx.bot.events.clear()
    return y


def _summon(y: Yard, x: float, z: float, nbt: str = "", awake: bool = True) -> None:
    more = 'Brain:{memories:{"minecraft:dig_cooldown":{value:{},ttl:1200L}}}' if awake else ""
    parts = ",".join(p for p in (more, nbt) if p)
    y.ask(f"summon warden {y.rel(x, 0, z)} {{{parts}}}")


def _digs(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    _summon(y, 0.5, 3.5, awake=False)
    line = []
    for t in range(0, 140, 10):
        line.append(y.count("warden"))
        ctx.step_ticks(10)
    y.check("there", line)
    ctx.bot.drain(0.1)
    y.check("sounds", _sounds(ctx))


def _stays(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    y.ask(f"summon warden {y.rel(0.5, 0, 3.5)}")
    ctx.step_ticks(2)
    y.check("cooldown", "ttl" in y.get("Brain.memories.minecraft:dig_cooldown", W))
    y.check("memories", _memories(y))
    ctx.step_ticks(150)
    y.check("still_there", y.count("warden"))
    y.check("data", y.get("anger", W))
    y.check("ears", y.get("listener.event_delay", W))


def _hears(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    _summon(y, 0.5, 6.5)
    ctx.step_ticks(5)
    y.put(0, 0, -6, "stone")
    ctx.bot.events.clear()
    y.ask(f"setblock {y.rel(0, 0, -6)} air destroy")
    ctx.step_ticks(16)
    ctx.bot.drain(0.1)
    y.check("clicks", [_sounds(ctx, "tendril"), _events(ctx)])
    y.check("anger", _anger(y))
    y.check("comes", y.until(lambda: y.count("warden", f",x={ctx.ox},y={ctx.oy},z={ctx.oz - 6},distance=..4") == 1, 200))


def _angry_at(ctx: ScenarioContext) -> None:
    """Whom it hears three times."""
    y = _yard(ctx)
    _summon(y, 0.5, 6.5)
    y.ask(f"summon cow {y.rel(0.5, 0, -6.5)} {{NoAI:1b,Silent:1b,Tags:[prey],attributes:[{{id:max_health,base:900d}}],Health:900f}}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    seen = []
    for _ in range(4):
        y.ask("damage @e[tag=prey,limit=1] 1")
        ctx.step_ticks(20)
        seen.append(len(_anger(y)))
        # It hears nothing for forty ticks after it heard something, which takes time to get there.
        ctx.step_ticks(36)
    y.check("suspects", seen)
    y.check("roars", y.until(lambda: "entity.warden.roar" in _sounds(ctx), 200))
    y.check("strikes", y.until(lambda: 4 in _events(ctx) or 62 in _events(ctx), 300))
    ctx.bot.drain(0.1)
    y.check("hurt", y.until(lambda: y.count("cow", ",nbt=!{Health:900f},tag=prey") == 1, 100))


def _hit(ctx: ScenarioContext) -> None:
    """Struck, it does not roar first."""
    y = _yard(ctx)
    _summon(y, 0.5, 5.5)
    y.ask(f"summon zombie {y.rel(0.5, 0, -2.5)} {{NoAI:1b,Silent:1b,Tags:[foe],attributes:[{{id:max_health,base:900d}}],Health:900f}}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    y.ask(f"damage {W} 5 mob_attack by @e[tag=foe,limit=1]")
    ctx.step_ticks(1)
    y.check("anger", _anger(y))
    y.check("health", y.get("Health", W))
    y.check("strikes", y.until(lambda: 4 in _events(ctx), 200))
    ctx.bot.drain(0.1)
    y.check("sounds", _sounds(ctx, "impact", "roar"))
    y.check("cooldown", "sonic_boom_cooldown" in _memories(y))


def _booms(ctx: ScenarioContext) -> None:
    """Out of reach, it uses its voice."""
    y = _yard(ctx)
    ctx.fill(-6, 0, -6, -4, 2, -4, "stone")
    _summon(y, 5.5, 5.5)
    y.ask(f"summon zombie {y.rel(-4.5, 3, -4.5)} {{NoAI:1b,Silent:1b,Tags:[foe],attributes:[{{id:max_health,base:900d}}],Health:900f,equipment:{{head:{{id:stone}}}}}}")
    ctx.step_ticks(5)
    ctx.bot.events.clear()
    y.ask(f"damage {W} 5 mob_attack by @e[tag=foe,limit=1]")
    y.check("charges", y.until(lambda: 62 in _events(ctx), 400))
    ctx.step_ticks(36)
    ctx.bot.drain(0.1)
    y.check("sounds", _sounds(ctx, "sonic"))
    y.check("hurt", y.get("Health", "@e[tag=foe,limit=1]"))


def _smells(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    _summon(y, 0.5, 5.5)
    y.ask(f"summon cow {y.rel(0.5, 0, 1.5)} {{NoAI:1b,Silent:1b}}")
    y.check("sniffs", y.until(lambda: "entity.warden.sniff" in _sounds(ctx), 300, 10))
    y.check("cooldown", "sniff_cooldown" in _memories(y))
    y.until(lambda: len(_anger(y)) > 0, 300, 10)
    y.check("suspects", len(_anger(y)))


def _scares(ctx: ScenarioContext) -> None:
    y = _yard(ctx)
    ctx.ask(f"gamemode survival {ME}")
    ctx.ask(f"effect give {ME} resistance infinite 4 true")
    ctx.ask(f"tp {ME} {y.rel(-6.5, 0, -6.5)}")
    _summon(y, 6.5, 6.5, "NoAI:0b")
    lit = f"execute if entity @a[name={ME},nbt={{active_effects:[{{id:\"minecraft:darkness\"}}]}}]"
    y.check("dark", y.until(lambda: any("pass" in s for s in y.ask(lit)), 140, 10))


def _comes_up(ctx: ScenarioContext) -> None:
    ctx.ask("difficulty normal")
    swept(ctx)
    ctx.ask(f"gamemode creative {ME}")
    ctx.fill(-7, -1, -7, 7, -1, 7, "stone")
    ctx.setblock(3, 0, 0, "sculk_shrieker[can_summon=true]{warning_level:4}")
    ctx.ask(f"summon marker {ctx.ox} {ctx.oy} {ctx.oz}")
    ctx.setblock(3, 0, 0, "sculk_shrieker[can_summon=true,shrieking=true]{warning_level:4}")
    ctx.bot.events.clear()
    y = Yard.__new__(Yard)
    y.ctx, y.rel = ctx, lambda a, b, c: f"{ctx.ox + a} {ctx.oy + b} {ctx.oz + c}"
    # Taking it away has it answer at once.
    ctx.ask(f"setblock {y.rel(3, 0, 0)} air destroy")
    ctx.step_ticks(2)
    y.check("came", y.count("warden"))
    ctx.step_ticks(3)
    y.check("health", y.get("Health", W))
    y.check("memories", _memories(y))
    ctx.ask(f"damage {W} 50")
    y.check("cannot_be_hurt", y.get("Health", W))
    ctx.step_ticks(140)
    ctx.bot.drain(0.1)
    y.check("sounds", _sounds(ctx))
    y.check("up", "is_emerging" in _memories(y))
    ctx.ask(f"damage {W} 50")
    y.check("can_be_hurt", y.get("Health", W))


def get_scenarios() -> list[Scenario]:
    def make(name: str, run: Callable[[ScenarioContext], None]) -> Scenario:
        return Scenario(id=f"warden_{name}", category="wardens", description=f"Warden: {name.replace('_', ' ')}", run_fn=run)

    return [
        make("digs", _digs),
        make("stays", _stays),
        make("hears", _hears),
        make("angry_at", _angry_at),
        make("hit", _hit),
        make("booms", _booms),
        make("smells", _smells),
        make("scares", _scares),
        make("comes_up", _comes_up),
    ]
