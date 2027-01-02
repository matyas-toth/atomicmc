"""Fishing rods: casting, hooking things, biting fish, and what the rod suffers."""

from __future__ import annotations

import re

from harness.dsl import Scenario, ScenarioContext

ME = "OracleA"
HOOK = "@e[type=fishing_bobber,limit=1]"
# Does not walk off, but can be pulled
STAYS = "{attributes:[{id:movement_speed,base:0d}]}"


def _numbers(lines: list[str]) -> list[float]:
    m = re.search(r"\[([^\]]*)\]", lines[-1]) if lines else None
    return [float(x.strip().rstrip("dfLsb")) for x in m.group(1).split(",")] if m else []


def _rod(ctx: ScenarioContext, more: str = "") -> None:
    ctx.ask(f"item replace entity {ME} weapon.mainhand with fishing_rod{more}")
    ctx.bot.drain(0.2)


def _look(ctx: ScenarioContext, yaw: float, pitch: float) -> None:
    ctx.ask(f"tp {ME} {ctx.ox + 0.5} {ctx.oy} {ctx.oz - 5.5} {yaw} {pitch}")
    ctx.bot.drain(0.2)


def _cast(ctx: ScenarioContext, yaw: float = 0, pitch: float = 0) -> None:
    _look(ctx, yaw, pitch)
    ctx.bot.send_use_item(0, yaw, pitch)
    ctx.bot.drain(0.1)


def _wear(ctx: ScenarioContext) -> list[str]:
    return ctx.ask(f"data get entity {ME} SelectedItem.components")


def _there(ctx: ScenarioContext) -> list[str]:
    return ctx.ask("execute if entity @e[type=fishing_bobber]")


def _on_land(ctx: ScenarioContext) -> None:
    """A bobber that lies on the floor touches it only now and then, and only then does the rod wear."""
    for name, state in (("touching", "1b"), ("not_touching", "0b")):
        ctx.ask("kill @e[type=fishing_bobber]")
        _rod(ctx)
        _cast(ctx, 0, 10)
        ctx.step_ticks(50)
        ctx.record_check(f"{name}_cast", _there(ctx))
        p = _numbers(ctx.ask(f"data get entity {HOOK} Pos"))
        ctx.record_check(f"{name}_lands_on_the_floor", [round(v, 1) for v in p[1:2]])
        ctx.record_check(f"{name}_not_far", bool(p) and -4 < p[2] - ctx.oz < 8)
        for _ in range(60):
            if state in " ".join(ctx.ask(f"data get entity {HOOK} OnGround")):
                break
            ctx.step_ticks(1)
        ctx.record_check(name, ctx.ask(f"data get entity {HOOK} OnGround"))
        ctx.bot.send_use_item(0, 0, 10)
        ctx.step_ticks(1)
        ctx.record_check(f"{name}_back", _there(ctx))
        ctx.record_check(f"{name}_wear", _wear(ctx))


def _in_the_air(ctx: ScenarioContext) -> None:
    _rod(ctx)
    _cast(ctx, 0, -60)
    ctx.bot.send_use_item(0, 0, -60)
    ctx.bot.drain(0.5)
    ctx.record_check("back", _there(ctx))
    ctx.record_check("wear", _wear(ctx))


def _hooks(kind: str, nbt: str):
    def run(ctx: ScenarioContext) -> None:
        _rod(ctx)
        x, y, z = ctx.abs_fpos(0.5, 0, -3.5)
        ctx.ask(f"summon {kind} {x} {y} {z} {nbt}")
        ctx.bot.drain(0.3)
        _cast(ctx, 0, 32 if kind != "item" else 37)
        ctx.bot.drain(1.0)
        near = ctx.ask(f"execute at @e[type={kind},limit=1,distance=..20] if entity @e[type=fishing_bobber,distance=..2.5]")
        ctx.record_check("hooked", near)
        before = _numbers(ctx.ask(f"data get entity @e[type={kind},limit=1,distance=..20] Pos"))
        ctx.bot.send_use_item(0, 0, 20)
        ctx.bot.drain(0.6)
        after = _numbers(ctx.ask(f"data get entity @e[type={kind},limit=1,distance=..20] Pos"))
        ctx.record_check("pulled", bool(before) and (not after or after[2] < before[2] - 0.02))
        ctx.record_check("wear", _wear(ctx))

    return run


def _put_away(ctx: ScenarioContext) -> None:
    _rod(ctx)
    _cast(ctx, 0, 10)
    ctx.bot.drain(0.5)
    ctx.ask(f"item replace entity {ME} weapon.mainhand with stick")
    ctx.bot.drain(0.3)
    ctx.record_check("gone", _there(ctx))


def _taken_away(ctx: ScenarioContext) -> None:
    """Without its bobber, a rod is ready to be cast again."""
    _rod(ctx)
    for name in ("first", "second"):
        _cast(ctx, 0, -20)
        ctx.record_check(name, _there(ctx))
        ctx.ask("kill @e[type=fishing_bobber]")
        ctx.ticks(2)


def _too_far(ctx: ScenarioContext) -> None:
    _rod(ctx)
    _cast(ctx, 0, 10)
    ctx.bot.drain(0.5)
    x, y, z = ctx.abs_pos(0, 0, 0)
    ctx.ask(f"tp {ME} {x + 40} {y + 5} {z}")
    ctx.bot.drain(0.3)
    ctx.record_check("gone", _there(ctx))


def _catch(ctx: ScenarioContext) -> None:
    """A pond, a rod with lure, and patience."""
    ask = ctx.ask
    x, y, z = ctx.abs_pos(0, 0, 0)
    ask(f"fill {x - 5} {y - 1} {z - 3} {x + 5} {y - 1} {z + 7} glass")
    ask(f"fill {x - 6} {y - 1} {z - 4} {x + 6} {y + 1} {z + 8} glass")
    ask(f"fill {x - 5} {y - 1} {z - 3} {x + 5} {y + 1} {z + 7} water")
    ask(f"fill {x - 5} {y + 2} {z - 3} {x + 5} {y + 5} {z + 7} air")
    ask(f"fill {x - 1} {y + 1} {z - 6} {x + 1} {y + 1} {z - 4} glass")
    _rod(ctx, "[enchantments={lure:3}]")
    ask(f"tp {ME} {x + 0.5} {y + 2} {z - 4.5} 0 20")
    ctx.bot.drain(0.3)
    ctx.bot.events.clear()
    ctx.bot.send_use_item(0, 0, 20)
    ctx.bot.drain(2.0)
    p = _numbers(ask(f"data get entity {HOOK} Pos"))
    ctx.record_check("floats", bool(p) and abs(p[1] - (y + 1.9)) < 0.4)
    heard = lambda c: any(e["type"] == "entity_data" and e["entries"].get("9") is True for e in c.events)
    ctx.bot.drain_until(heard, timeout=60.0)
    ctx.record_check("bites", heard(ctx.bot))
    ctx.bot.send_use_item(0, 0, 20)
    ctx.bot.drain(0.2)
    ctx.record_check("one_thing", ask("execute if entity @e[type=item,distance=..20]") if _count(ctx) == 0 else "taken")
    ctx.bot.drain(2.5)
    ctx.record_check("in_the_bag", _count(ctx))
    ctx.record_check("gone", _there(ctx))
    ctx.record_check("wear", re.sub(r"count: \d+", "count", str(_wear(ctx))))
    ctx.record_check("experience", ctx.bot.xp_total > 0)


def _count(ctx: ScenarioContext) -> int:
    lines = ctx.ask(f"execute if items entity {ME} container.* *")
    found = re.findall(r"\d+", lines[-1]) if lines else []
    return int(found[-1]) - 1 if found and "pass" in lines[-1] else 0


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"fishing_{name}", category="fishing", description=f"Fishing: {name.replace('_', ' ')}", run_fn=run, **{"use_tick_freeze": False, **kw})

    return [
        make("on_land", _on_land, use_tick_freeze=True),
        make("in_the_air", _in_the_air),
        make("hooks_pig", _hooks("pig", STAYS), meta={"kind": "pig"}),
        make("hooks_cow", _hooks("cow", STAYS), meta={"kind": "cow"}),
        make("hooks_minecart", _hooks("minecart", "{}"), meta={"kind": "minecart"}),
        make("hooks_item", _hooks("item", "{Item:{id:stone,count:1},PickupDelay:32767}"), meta={"kind": "item"}),
        make("put_away", _put_away),
        make("taken_away", _taken_away),
        make("too_far", _too_far),
        make("catch", _catch),
    ]
