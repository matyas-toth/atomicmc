"""Nether portals, end portals and gateways: who gets through, when, and where they come out."""

from __future__ import annotations

import re
import time

from harness.dsl import Scenario, ScenarioContext

ME = "OracleA"


def _numbers(lines: list[str]) -> list[float]:
    m = re.search(r"\[([^\]]*)\]", lines[-1]) if lines else None
    return [round(float(x.strip().rstrip("dfLsb")), 3) for x in m.group(1).split(",")] if m else []


def _go_far(ctx: ScenarioContext, k: int) -> None:
    """Every scenario has its own place, so nobody finds the portals of the others."""
    ctx.ox, ctx.oz = 1000 * k, 1000 * k
    x, y, z = ctx.abs_pos(0, 0, 0)
    ctx.ask(f"tp {ME} {x + 0.5} {y} {z + 0.5}")
    ctx.bot.drain_until(lambda c: (x // 16, z // 16) in c.chunks, timeout=30.0)
    ctx.ask(f"fill {x - 8} {y - 2} {z - 8} {x + 8} {y - 1} {z + 8} stone")
    ctx.ask(f"tp {ME} {x + 0.5} {y} {z + 0.5}")


def _wait(ctx: ScenarioContext, n: int) -> None:
    """Let the world go on for so many ticks or a few more."""

    def now() -> int:
        return int(re.findall(r"\d+", str(ctx.ask("time query gametime")))[-1])

    end = now() + n
    while now() < end:
        ctx.bot.drain(0.05)


def _cooldown(lines: list[str]) -> str:
    n = [int(x) for x in re.findall(r", (\d+)\)", str(lines))]
    return "none" if not n or n[0] == 0 else "short" if n[0] <= 10 else "long"


def _frame(ctx: ScenarioContext, axis: str = "x", at: tuple[int, int, int] = (3, 0, 3), blocks: bool = True) -> None:
    """A portal of the smallest size whose lowest inner corner is at `at`."""
    x, y, z = ctx.abs_pos(*at)
    a, b = (1, 0) if axis == "x" else (0, 1)
    ctx.ask(f"fill {x - a} {y - 1} {z - b} {x + 2 * a} {y + 3} {z + 2 * b} obsidian")
    ctx.ask(f"fill {x} {y} {z} {x + a} {y + 2} {z + b} " + (f"nether_portal[axis={axis}]" if blocks else "air"))


def _settle(ctx: ScenarioContext, dimension: str, timeout: float = 60.0) -> None:
    """Wait for the client to arrive, then for the ground around it."""
    ctx.bot.drain_until(lambda c: dimension in c.dimension, timeout=timeout)
    ctx.bot.drain(1.0)
    x, _, z = (int(v // 16) for v in _numbers(ctx.ask(f"data get entity {ME} Pos")))
    ctx.bot.drain_until(lambda c: all((x + i, z + k) in c.chunks for i in (-1, 0, 1) for k in (-1, 0, 1)), timeout=timeout)


def _where(ctx: ScenarioContext, name: str, who: str = ME) -> None:
    ask = ctx.ask
    ctx.record_check(f"{name}_dimension", ask(f"data get entity {who} Dimension"))
    ctx.record_check(f"{name}_pos", _numbers(ask(f"data get entity {who} Pos")), kind="tolerance", eps=0.02)


def _portal_blocks(ctx: ScenarioContext, name: str, r: int = 24) -> None:
    """Every obsidian and portal block a client sees around itself."""
    p = _numbers(ctx.ask(f"data get entity {ME} Pos"))
    x0, y0, z0 = (int(v // 1) for v in p)
    out = []
    for y in range(max(y0 - 6, 0), y0 + 8):
        for z in range(z0 - r // 4, z0 + r // 4 + 1):
            for x in range(x0 - r // 4, x0 + r // 4 + 1):
                b = ctx.bot.get_block_from_chunks(x, y, z) or ""
                if "obsidian" in b or "portal" in b:
                    out.append(f"{x} {y} {z} {b.removeprefix('minecraft:')}")
    ctx.record_check(name, sorted(out))


def _walk(axis: str):
    def run(ctx: ScenarioContext) -> None:
        ctx.ask("gamerule playersNetherPortalDefaultDelay 20")
        _go_far(ctx, 2 if axis == "x" else 3)
        _frame(ctx, axis)
        x, y, z = ctx.abs_pos(3, 0, 3)
        dx, dz = (0.8, 0.6) if axis == "x" else (0.6, 0.8)
        ctx.ask(f"tp {ME} {x + dx} {y} {z + dz} 30 10")
        _settle(ctx, "nether")
        _where(ctx, "there")
        ctx.record_check("facing", _numbers(ctx.ask(f"data get entity {ME} Rotation")), kind="tolerance", eps=0.02)
        _portal_blocks(ctx, "made")
        # Out of the portal and back in
        p = _numbers(ctx.ask(f"data get entity {ME} Pos"))
        ctx.ask(f"execute in the_nether run tp {ME} {p[0]} {p[1] + 20} {p[2]}")
        ctx.bot.drain(2.0)
        ctx.ask(f"execute in the_nether run tp {ME} {p[0]} {p[1]} {p[2]}")
        _settle(ctx, "overworld")
        _where(ctx, "back")
        _portal_blocks(ctx, "still_one")

    return run


def _creative(ctx: ScenarioContext) -> None:
    ctx.ask("gamemode creative")
    _go_far(ctx, 4)
    _frame(ctx)
    x, y, z = ctx.abs_pos(3, 0, 3)
    ctx.ask(f"tp {ME} {x + 1} {y} {z + 0.5}")
    ctx.bot.drain_until(lambda c: "nether" in c.dimension, timeout=60.0)
    ctx.record_check("at_once", ctx.bot.dimension)


def _delay(ctx: ScenarioContext) -> None:
    ctx.ask("gamerule playersNetherPortalDefaultDelay 200")
    _go_far(ctx, 5)
    _frame(ctx)
    x, y, z = ctx.abs_pos(3, 0, 3)
    ctx.ask(f"tp {ME} {x + 1} {y} {z + 0.5}")
    _wait(ctx, 100)
    ctx.record_check("not_yet", ctx.ask(f"data get entity {ME} Dimension"))
    # A short step out costs time but not all of it.
    ctx.ask(f"tp {ME} {x + 1} {y} {z + 3.5}")
    _wait(ctx, 5)
    ctx.ask(f"tp {ME} {x + 1} {y} {z + 0.5}")
    _wait(ctx, 30)
    ctx.record_check("still_not", ctx.ask(f"data get entity {ME} Dimension"))
    ctx.bot.drain_until(lambda c: "nether" in c.dimension, timeout=60.0)
    ctx.record_check("then", ctx.ask(f"data get entity {ME} Dimension"))


def _others(ctx: ScenarioContext) -> None:
    """Things and animals go through at once."""
    ask = ctx.ask
    _go_far(ctx, 6)
    _frame(ctx)
    x, y, z = ctx.abs_pos(3, 0, 3)
    ask(f"execute in the_nether run forceload add {x // 8 - 24} {z // 8 - 24} {x // 8 + 24} {z // 8 + 24}")
    kinds = {
        "pig": "{NoAI:1b,Rotation:[45f,0f]}",
        "zombie": "{NoAI:1b,Silent:1b,PersistenceRequired:1b}",
        "minecart": "{}",
        "item": "{Item:{id:stone,count:3},Age:-32768}",
        "tnt": "{fuse:2000}",
        "experience_orb": "{Value:7}",
    }
    for kind, nbt in kinds.items():
        # Not to be taken for what those before it drop.
        ask(f"summon {kind} {x + 1} {y + 0.2} {z + 0.5} {nbt[:-1]}{',' if nbt != '{}' else ''}Tags:[through]}}")
        for _ in range(60):
            ctx.bot.drain(0.25)
            if any("pass" in s for s in ask(f"execute in the_nether positioned 750 64 750 if entity @e[type={kind},tag=through,distance=..200]")):
                break
        who = f"@e[type={kind},tag=through,distance=..200,limit=1]"
        there = f"execute in the_nether positioned 750 64 750 run data get entity {who}"
        ctx.record_check(f"{kind}_there", _numbers(ask(f"{there} Pos")), kind="tolerance", eps=0.3)
        ctx.record_check(f"{kind}_waits", _cooldown(ask(f"{there} PortalCooldown")))
        ask(f"execute in the_nether positioned 750 64 750 run kill @e[type={kind},distance=..200]")
    ask("execute in the_nether run forceload remove all")


def _end(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(3, 0, 3)
    ask("execute in the_end run forceload add 96 -8 111 8")
    ctx.bot.drain(2.0)
    ask("execute in the_end run setblock 102 50 2 oak_planks")
    ask(f"setblock {x} {y} {z} end_portal")
    ask(f"tp {ME} {x + 0.5} {y} {z + 0.5} 10 20")
    _settle(ctx, "the_end")
    _where(ctx, "end")
    ctx.record_check("facing", _numbers(ask(f"data get entity {ME} Rotation")), kind="tolerance", eps=0.02)
    _portal_blocks(ctx, "platform")
    ctx.record_check("plank", ask("execute in the_end run execute if entity @e[type=item,x=102,y=50,z=2,distance=..6]"))
    # Back over the credits
    ctx.bot.events.clear()
    ask("execute in the_end run setblock 98 49 0 end_portal")
    ctx.bot.drain(0.2)
    ask(f"execute in the_end run tp {ME} 98.5 49 0.5")
    ctx.bot.drain(1.5)
    ctx.record_check("still_in_the_end", ctx.bot.dimension)
    ctx.bot.send_client_command(0)
    _settle(ctx, "overworld")
    ctx.record_check("home", ask(f"data get entity {ME} Dimension"))
    ctx.record_check("seen", ask(f"data get entity {ME} seenCredits"))
    ctx.record_check("xp", ask(f"xp query {ME} levels"))
    ask("execute in the_end run forceload remove all")


def _gateway(ctx: ScenarioContext) -> None:
    ask = ctx.ask
    x, y, z = ctx.abs_pos(3, 0, 3)
    ex, ey, ez = ctx.abs_pos(-5, 0, -5)
    ask(f"setblock {x} {y} {z} end_gateway{{exit_portal:[I;{ex},{ey},{ez}],ExactTeleport:1b}}")
    ask(f"tp {ME} {x + 0.5} {y} {z + 0.5} 10 20")
    ctx.bot.drain(1.0)
    _where(ctx, "exact")
    ask(f"fill {ex} {ey} {ez} {ex} {ey + 5} {ez} stone")
    ask(f"setblock {x} {y} {z} air")
    ask(f"setblock {x} {y} {z} end_gateway{{exit_portal:[I;{ex + 1},{ey},{ez}]}}")
    ask(f"summon pig {x + 0.5} {y} {z + 0.5} {{NoAI:1b,Tags:[p]}}")
    ctx.bot.drain(1.0)
    _where(ctx, "near", "@e[tag=p,limit=1]")
    ctx.record_check("cooldown", _cooldown(ask("data get entity @e[tag=p,limit=1] PortalCooldown")))


def _first_end(ctx: ScenarioContext) -> None:
    """Enter an unexplored End from a rainy Overworld through an End portal."""
    ask = ctx.ask
    x, z = int(ctx.bot.x // 1), int(ctx.bot.z // 1)
    ask("gamemode creative")
    ask(f"fill {x-1} 218 {z-1} {x+1} 218 {z+1} stone")
    ask(f"fill {x-1} 219 {z-1} {x+1} 219 {z+1} end_portal")
    ask("weather rain 600s")
    ctx.record_check("rain_before_entering", ctx.bot.drain_until(lambda c: c.game_events.get(7, 0) >= 1.0, timeout=15))
    ctx.bot.game_events.clear()
    ask(f"tp {ME} {x+0.5} 219 {z+0.5}")
    _settle(ctx, "the_end", timeout=90)
    ctx.record_check("entered_end", ctx.bot.dimension)
    ctx.record_check("no_credits_on_entry", 4 not in ctx.bot.game_events)
    ctx.record_check("no_rain_in_end", ctx.bot.game_events.get(7, 0) == 0)

    def passes(command: str) -> bool:
        return any("commands.execute.conditional.pass" in line for line in ask(f"execute in the_end {command}"))

    deadline = time.monotonic() + 90
    dragon_spawned = False
    while time.monotonic() < deadline:
        dragon_spawned = passes("positioned 0 128 0 if entity @e[type=ender_dragon,distance=..192]")
        if dragon_spawned:
            break
        ctx.bot.drain(0.25)
    ctx.record_check("dragon_spawned", dragon_spawned)
    at_surface = "positioned 0 0 0 positioned over motion_blocking_no_leaves"
    ctx.record_check("fountain_at_surface", passes(f"{at_surface} if block ~ ~-1 ~ bedrock"))
    ctx.record_check("fountain_closed", passes(f"{at_surface} if block ~1 ~-4 ~ air"))
    ask(f"execute in the_end {at_surface} run tp {ME} ~ ~ ~")
    _settle(ctx, "the_end")
    ctx.record_check("client_sees_fountain", ctx.bot.get_block_from_chunks(0, int(ctx.bot.y) - 1, 0) == "minecraft:bedrock")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        kw.setdefault("use_tick_freeze", False)
        return Scenario(id=f"portal_{name}", category="portals", description=f"Portals: {name.replace('_', ' ')}", run_fn=run, **kw)

    return [
        make("walk_x", _walk("x"), meta={"axis": "x"}),
        make("walk_z", _walk("z"), meta={"axis": "z"}),
        make("creative", _creative),
        make("delay", _delay),
        make("others", _others),
        make("end", _end),
        make("gateway", _gateway),
        make("first_end", _first_end, level_type="normal", needs_fresh_server=True),
    ]
